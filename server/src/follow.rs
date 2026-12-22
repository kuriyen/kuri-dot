//! `chat.follow`: a person's conversations as they change, on a Kuri Link
//! stream.
//!
//! Each [`Event`] is a frame as Kuri Link's own are: its length in 4 bytes,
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
//! must leave room for the rest, or nothing in the home is answered.

use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kuri_dot_chat::api::Event;
use kuri_dot_chat::chat::Updates;
use kuri_dot_chat::{Chat, Code, Dot, Fault};
use kuri_link::Duplex;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout_at};

/// How long a stream lasts, and so how long an unpaired device still hears.
pub const LIFE: Duration = Duration::from_secs(60);

/// How often a quiet stream says that it is there.
pub const HEARTBEAT: Duration = Duration::from_secs(20);

/// How long past its life a stream may take to write what it began.
const GRACE: Duration = Duration::from_secs(5);

/// The most streams one person may have open, on all their devices, and the
/// most there may be in all. One more closes an old one.
pub const MAX_OF_ONE: usize = 8;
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
    /// Something the asker is told.
    With(Fault),
    /// It no longer takes what is written, or not in time.
    Broken,
}

impl From<Fault> for Ended {
    fn from(fault: Fault) -> Ended {
        Ended::With(fault)
    }
}

/// Tells `me` over `duplex` of `first`, which is what changed since they
/// last followed, and then of what changes, for as long as `admitted` says
/// they may hear it.
pub async fn follow<A>(
    chat: &Chat,
    me: &Dot,
    first: (Event, Updates),
    place: Place,
    duplex: Duplex,
    admitted: impl Fn() -> A,
) where
    A: Future<Output = Result<(), Fault>>,
{
    let Duplex { send, mut recv } = duplex;
    let mut out = Out {
        send,
        place,
        until: Instant::now() + LIFE + GRACE,
    };
    // Cut off anywhere when the asker leaves: nobody reads what is left.
    let ended = tokio::select! {
        ended = tell(chat, me, first, &mut out, admitted) => ended,
        () = left(&mut recv) => return,
    };
    if let Ended::With(fault) = &ended {
        let fault = fault.to_string();
        let _ = out.frame(&Event::End { fault }).await;
    }
    if !matches!(ended, Ended::Broken) {
        let _ = out.send.shutdown().await;
    }
}

async fn tell<A>(
    chat: &Chat,
    me: &Dot,
    (ready, mut updates): (Event, Updates),
    out: &mut Out,
    admitted: impl Fn() -> A,
) -> Ended
where
    A: Future<Output = Result<(), Fault>>,
{
    let start = Instant::now();
    let mut beat = interval_at(start + HEARTBEAT, HEARTBEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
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
                changed = chat.changed(&updates.after) => changed?,
                // Then looks for itself too: another process may have
                // written without this one hearing of it.
                _ = beat.tick() => {
                    admitted().await?;
                    out.event(&Event::Heartbeat {}).await?;
                }
            }
            admitted().await?;
            updates = chat.updates(me, Some(&updates.after)).await?;
        }
    }
    .await;
    match result {
        Ok(()) => Ended::Quietly,
        Err(ended) => ended,
    }
}

fn closed() -> Fault {
    Fault::new(
        Code::TooManyStreams,
        "closed for a newer one; follow again only when someone looks",
    )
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
    async fn event(&mut self, event: &Event) -> Result<(), Ended> {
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
    async fn frame(&mut self, event: &Event) -> io::Result<()> {
        let soon = Instant::now() + GRACE;
        timeout_at(soon, self.send.write_all(&frame(event))).await?
    }
}

fn frame(event: &Event) -> Vec<u8> {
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
