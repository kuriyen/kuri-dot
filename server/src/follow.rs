//! `chat.follow`, `calendar.follow` and `note.follow`: what changes for someone, as it does,
//! on a Kuri Link stream.
//!
//! Each event is a frame as Kuri Link's own are: its length in 4 bytes,
//! big-endian, then CBOR. The asker sends nothing; closing their side ends
//! the stream.
//!
//! **A stream is short.** The gateway admits a device when it opens a stream
//! and not again while the stream lasts, so one that never ended would go on
//! telling a device that was unpaired since. After [`LIFE`] it ends, with no
//! last event, and whoever follows opens the next one from the cursor they
//! have, which the gateway admits or not. Nothing is missed in between.
//!
//! **There are only so many.** Every request the gateway forwards here is a
//! stream of one connection, which takes 100 at a time. Those that stay open
//! must leave room for the rest, or nothing in the home is answered. So those
//! of every app are counted together.

use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kuri_dot_log::Dot;
use kuri_link::{Duplex, OpenHandler};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout_at};

/// What is followed on such a stream: chat, calendars or notes. A fault is what it
/// prints as.
pub trait Followed: Send + Sync + 'static {
    type Event: Serialize + Send + Sync;
    type Cursor: Clone + Send + Sync;

    /// What is new for `me` after a cursor; without one, nothing, and the
    /// cursor of now.
    fn updates(
        &self,
        me: &Dot,
        after: Option<&Self::Cursor>,
    ) -> impl Future<Output = Result<News<Self>, String>> + Send;

    /// Answers once anything at all may have changed after a cursor.
    fn changed(&self, after: &Self::Cursor) -> impl Future<Output = Result<(), String>> + Send;

    /// The first event.
    fn ready(cursor: Self::Cursor) -> Self::Event;

    fn heartbeat() -> Self::Event;

    /// The last event, when the stream ends for a reason.
    fn end(fault: String) -> Self::Event;

    /// The fault of a stream closed for a newer one.
    fn too_many(why: &str) -> String;
}

/// What is new for someone who follows.
pub struct News<F: Followed + ?Sized> {
    pub events: Vec<F::Event>,
    /// Where to go on.
    pub after: F::Cursor,
    /// There is more after that already.
    pub more: bool,
}

/// How long a stream lasts, and so how long an unpaired device still hears.
pub const LIFE: Duration = Duration::from_secs(60);

/// How often a quiet stream says that it is there.
pub const HEARTBEAT: Duration = Duration::from_secs(20);

/// How long past its life a stream may take to write what it began.
const GRACE: Duration = Duration::from_secs(5);

/// The most streams one person may have open, on all their devices and of
/// every app, and the most there may be in all. One more closes an old one.
pub const MAX_OF_ONE: usize = 12;
pub const MAX_STREAMS: usize = 64;

/// The streams that are open.
#[derive(Debug, Clone, Default)]
pub struct Streams(Arc<Mutex<Open>>);

#[derive(Debug, Default)]
struct Open {
    next: u64,
    /// Oldest first.
    streams: Vec<Stream>,
}

#[derive(Debug)]
struct Stream {
    number: u64,
    of: Dot,
    /// Told to ask again whether its asker is let in, and dropped to close
    /// the stream.
    open: watch::Sender<()>,
}

/// A stream's place among those open, given up when it is dropped.
#[derive(Debug)]
pub struct Place {
    number: u64,
    streams: Streams,
    open: watch::Receiver<()>,
}

impl Streams {
    fn lock(&self) -> MutexGuard<'_, Open> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.lock().streams.len()
    }

    /// A place for one more stream of `of`'s. If there is none, their oldest
    /// is closed, or, when everyone's together are too many, the oldest of
    /// whoever has the most.
    pub fn open(&self, of: &Dot) -> Place {
        let mut open = self.lock();
        let count = |dot: &Dot| open.streams.iter().filter(|s| s.of == *dot).count();
        let closing = if count(of) >= MAX_OF_ONE {
            Some(of.clone())
        } else if open.streams.len() >= MAX_STREAMS {
            let most = open.streams.iter().max_by_key(|s| count(&s.of));
            most.map(|s| s.of.clone())
        } else {
            None
        };
        if let Some(oldest) = closing.and_then(|of| open.streams.iter().position(|s| s.of == of)) {
            open.streams.remove(oldest);
        }
        let number = open.next;
        open.next += 1;
        let (sender, receiver) = watch::channel(());
        open.streams.push(Stream {
            number,
            of: of.clone(),
            open: sender,
        });
        Place {
            number,
            streams: self.clone(),
            open: receiver,
        }
    }
}

impl Streams {
    /// Has every stream ask now whether its asker is still let in: one whose
    /// is not ends.
    pub fn wake(&self) {
        for stream in &self.lock().streams {
            stream.open.send_replace(());
        }
    }
}

impl Place {
    /// Answers once the stream is to close for a newer one.
    async fn taken(&self) {
        let mut open = self.open.clone();
        while open.changed().await.is_ok() {}
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut open = self.streams.lock();
        open.streams.retain(|s| s.number != self.number);
    }
}

/// Why a stream ends.
enum Ended {
    /// Its time is up, or the asker left.
    Quietly,
    /// A fault the asker is told.
    With(String),
    /// It no longer takes what is written, or not in time.
    Broken,
}

impl From<String> for Ended {
    fn from(fault: String) -> Ended {
        Ended::With(fault)
    }
}

/// Opens a stream that tells `me` what changed `after` a cursor, and then of
/// what changes, for as long as `admitted` says they may hear it.
///
/// Asked before the stream is accepted: a cursor that is no good is refused,
/// as a call would be.
pub async fn open<F: Followed, A>(
    followed: Arc<F>,
    streams: &Streams,
    me: Dot,
    after: Option<F::Cursor>,
    admitted: impl Fn() -> A + Send + Sync + 'static,
) -> Result<OpenHandler, String>
where
    A: Future<Output = Result<(), String>> + Send,
{
    let updates = followed.updates(&me, after.as_ref()).await?;
    let ready = F::ready(after.unwrap_or_else(|| updates.after.clone()));
    let place = streams.open(&me);
    Ok(Box::new(move |duplex| {
        Box::pin(async move {
            follow(&*followed, &me, (ready, updates), place, duplex, admitted).await;
        })
    }))
}

async fn follow<F: Followed, A>(
    followed: &F,
    me: &Dot,
    first: (F::Event, News<F>),
    place: Place,
    duplex: Duplex,
    admitted: impl Fn() -> A,
) where
    A: Future<Output = Result<(), String>>,
{
    let Duplex { send, mut recv } = duplex;
    let mut out = Out {
        send,
        place,
        until: Instant::now() + LIFE + GRACE,
    };
    // Cut off anywhere when the asker leaves: nobody reads what is left.
    let ended = tokio::select! {
        ended = tell(followed, me, first, &mut out, admitted) => ended,
        () = left(&mut recv) => return,
    };
    let broken = matches!(ended, Ended::Broken);
    if let Ended::With(fault) = ended {
        let _ = out.last(&F::end(fault)).await;
    }
    if !broken {
        let _ = out.send.shutdown().await;
    }
}

async fn tell<F: Followed, A>(
    followed: &F,
    me: &Dot,
    (ready, mut updates): (F::Event, News<F>),
    out: &mut Out,
    admitted: impl Fn() -> A,
) -> Ended
where
    A: Future<Output = Result<(), String>>,
{
    let start = Instant::now();
    let mut beat = interval_at(start + HEARTBEAT, HEARTBEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let closed = || F::too_many("closed for a newer one; follow again only when someone looks");
    let result: Result<(), Ended> = async {
        out.event(&ready).await?;
        loop {
            for event in &updates.events {
                out.event(event).await?;
            }
            tokio::select! {
                biased;
                () = sleep_until(start + LIFE) => return Ok(()),
                // Woken, or closed.
                woken = out.place.open.changed() => woken.map_err(|_| closed())?,
                () = std::future::ready(()), if updates.more => {}
                changed = followed.changed(&updates.after) => changed?,
                // Then looks for itself too: another process may have
                // written without this one hearing of it.
                _ = beat.tick() => {
                    admitted().await?;
                    out.event(&F::heartbeat()).await?;
                }
            }
            admitted().await?;
            updates = followed.updates(me, Some(&updates.after)).await?;
        }
    }
    .await;
    match result {
        Ok(()) => Ended::Quietly,
        Err(ended) => ended,
    }
}

struct Out {
    send: Box<dyn AsyncWrite + Send + Unpin>,
    place: Place,
    /// When whatever is still being written is given up.
    until: Instant,
}

impl Out {
    /// Writes one event. An asker who does not read is not waited for once
    /// the place is wanted, nor past the stream's life.
    async fn event(&mut self, event: &impl Serialize) -> Result<(), Ended> {
        let frame = frame(event);
        let written = tokio::select! {
            biased;
            written = timeout_at(self.until, self.send.write_all(&frame)) => written,
            () = self.place.taken() => return Err(Ended::Broken),
        };
        match written {
            Ok(Ok(())) => Ok(()),
            _ => Err(Ended::Broken),
        }
    }

    /// Writes the last event, whether or not the place is still there.
    async fn last(&mut self, event: &impl Serialize) -> io::Result<()> {
        let soon = Instant::now() + GRACE;
        timeout_at(soon, self.send.write_all(&frame(event))).await?
    }
}

fn frame(event: &impl Serialize) -> Vec<u8> {
    let mut frame = vec![0; 4];
    ciborium::into_writer(event, &mut frame).expect("an event serializes");
    let length = u32::try_from(frame.len() - 4).expect("an event is far below 4 GiB");
    frame[..4].copy_from_slice(&length.to_be_bytes());
    frame
}

/// Answers once the asker closes their side, or is gone. What they send is
/// not read as anything.
async fn left(recv: &mut (dyn AsyncRead + Send + Unpin)) {
    let mut nothing = [0; 256];
    while matches!(recv.read(&mut nothing).await, Ok(1..)) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(place: &Place) -> bool {
        place.open.has_changed().is_err()
    }

    #[test]
    fn when_all_are_too_many_whoever_has_the_most_loses_one() {
        let streams = Streams::default();
        let dot = |n: usize| -> Dot { format!("p{n}").parse().unwrap() };
        // Seven each for nine people, and one more for the last.
        let mut places: Vec<Place> = (0..63).map(|n| streams.open(&dot(n % 9))).collect();
        places.push(streams.open(&dot(8)));
        assert_eq!(streams.count(), MAX_STREAMS);
        assert!(!places.iter().any(closed));

        let new = streams.open(&dot(100));
        assert_eq!(streams.count(), MAX_STREAMS);
        let gone: Vec<usize> = (0..places.len()).filter(|&n| closed(&places[n])).collect();
        assert_eq!(gone, [8], "the oldest of p8");
        assert!(!closed(&new));

        places.clear();
        assert_eq!(streams.count(), 1);
    }
}
