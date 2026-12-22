//! `chat.upload` and `chat.download`: the bytes of one file, on a Kuri Link
//! stream of their own.
//!
//! **There are only so many at once**, for the reason that there are only so
//! many followed streams (see [`crate::follow`]). One more is refused, and
//! asked for again once another is done: unlike a followed stream, one that
//! was closed halfway would have been for nothing.

use std::io::{self, Read};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use kuri_dot_chat::api::{Upload, Uploaded};
use kuri_dot_chat::blocks::Bytes;
use kuri_dot_chat::{Code, Dot, Fault};
use kuri_link::Duplex;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use crate::files::{Folder, Incoming};

/// The most files one person may send and fetch at once, on all their
/// devices, and the most there may be in all.
pub const MAX_OF_ONE: usize = 6;
pub const MAX_TRANSFERS: usize = 24;

/// How long nothing may move before a transfer is given up.
pub const STALL: Duration = Duration::from_secs(60);

/// How much is read from the disk or written to it at a time.
const CHUNK: usize = 256 * 1024;

/// Whose files are on their way.
#[derive(Debug, Clone, Default)]
pub struct Transfers(Arc<Mutex<Vec<Dot>>>);

/// A transfer's place among them, given up when it is dropped.
#[derive(Debug)]
pub struct Place {
    of: Dot,
    transfers: Transfers,
}

impl Transfers {
    fn lock(&self) -> MutexGuard<'_, Vec<Dot>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A place for one more file of `of`'s, if there is one.
    pub fn begin(&self, of: &Dot) -> Result<Place, Fault> {
        let mut there = self.lock();
        let theirs = there.iter().filter(|dot| *dot == of).count();
        if theirs >= MAX_OF_ONE || there.len() >= MAX_TRANSFERS {
            return Err(Fault::new(
                Code::TooManyStreams,
                "too many files at once; ask again when another is done",
            ));
        }
        there.push(of.clone());
        Ok(Place {
            of: of.clone(),
            transfers: self.clone(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut there = self.transfers.lock();
        if let Some(n) = there.iter().position(|dot| *dot == self.of) {
            there.swap_remove(n);
        }
    }
}

/// Takes the bytes of a file over `duplex`, keeps them if they are as many
/// as were said, and answers with one [`Uploaded`].
pub async fn take(files: &Folder, ask: &Upload, file: Incoming, duplex: Duplex, _place: Place) {
    let Duplex { mut send, mut recv } = duplex;
    let answer = match receive(files, ask, file, &mut recv).await {
        Ok(Bytes { file, size }) => Uploaded::Kept { file, size },
        Err(fault) => fault.into(),
    };
    let mut bytes = Vec::new();
    ciborium::into_writer(&answer, &mut bytes).expect("an answer serializes");
    // Whoever is gone by now sends it again, and it is the same file.
    let _ = timeout(STALL, async {
        send.write_all(&bytes).await?;
        send.shutdown().await
    })
    .await;
}

async fn receive(
    files: &Folder,
    ask: &Upload,
    mut file: Incoming,
    recv: &mut (dyn AsyncRead + Send + Unpin),
) -> Result<Bytes, Fault> {
    let wrong = |why: String| Fault::new(Code::BadRequest, why);
    let mut left = ask.size;
    let mut chunk = Vec::with_capacity(CHUNK);
    loop {
        chunk.clear();
        while chunk.len() < CHUNK {
            let mut room = (&mut *recv).take((CHUNK - chunk.len()) as u64);
            match timeout(STALL, room.read_buf(&mut chunk)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(_)) => {}
                Ok(Err(e)) => return Err(wrong(format!("the file was cut off: {e}"))),
                Err(_) => return Err(wrong("the file stopped coming".into())),
            }
        }
        if chunk.is_empty() {
            break;
        }
        left = left
            .checked_sub(chunk.len() as u64)
            .ok_or_else(|| wrong(format!("more than the {} bytes it was to be", ask.size)))?;
        (file, chunk) = off_thread(move || {
            file.write(&chunk)?;
            Ok((file, chunk))
        })
        .await
        .map_err(storage)?;
    }
    if left > 0 {
        return Err(wrong(format!("{left} of {} bytes are missing", ask.size)));
    }
    files.keep(&ask.conversation, file).await.map_err(storage)
}

/// Sends what is left of `file` over `duplex`, and the end. If it cannot be
/// read any further there is no more to say than that it stops: whoever
/// fetches counts the bytes.
pub async fn give(mut file: std::fs::File, duplex: Duplex, _place: Place) {
    // Their side may be closed already: they have nothing to say.
    let Duplex { mut send, .. } = duplex;
    let mut chunk = Vec::with_capacity(CHUNK);
    loop {
        let read = off_thread(move || {
            chunk.clear();
            (&mut file).take(CHUNK as u64).read_to_end(&mut chunk)?;
            Ok((file, chunk))
        });
        match read.await {
            Ok(read) => (file, chunk) = read,
            Err(e) => return eprintln!("reading a file of chat's: {e}"),
        }
        if chunk.is_empty() {
            let _ = timeout(STALL, send.shutdown()).await;
            return;
        }
        if !matches!(timeout(STALL, send.write_all(&chunk)).await, Ok(Ok(()))) {
            return;
        }
    }
}

async fn off_thread<T: Send + 'static>(
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(io::Error::other)?
}

fn storage(e: impl std::fmt::Display) -> Fault {
    Fault::new(Code::Storage, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_given_up_with_the_transfer() {
        let transfers = Transfers::default();
        let dot = |n: usize| -> Dot { format!("p{n}").parse().unwrap() };
        let mut places: Vec<Place> = (0..MAX_OF_ONE)
            .map(|_| transfers.begin(&dot(0)).unwrap())
            .collect();
        let refused = transfers.begin(&dot(0)).unwrap_err();
        assert_eq!(refused.code, Code::TooManyStreams);
        places.pop();
        places.push(transfers.begin(&dot(0)).unwrap());

        for n in MAX_OF_ONE..MAX_TRANSFERS {
            places.push(transfers.begin(&dot(n)).unwrap());
        }
        assert!(transfers.begin(&dot(100)).is_err(), "too many in all");
        places.clear();
        assert!(transfers.lock().is_empty());
    }
}
