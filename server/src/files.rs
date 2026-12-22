//! The bytes of the files in chat, in a folder: one folder in it for each
//! conversation, and in that each file under its id. Nothing else in
//! kuri-dot knows that it is a folder.
//!
//! A file is written under `tmp` and moved to its place once it is whole and
//! on disk, so what is in a conversation's folder is what its name says.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kuri_dot_chat::blocks::Bytes;
use kuri_dot_chat::store::Answer;
use kuri_dot_chat::{Code, ConversationId, Fault, FileId, Files, StoreError};
use sha2::{Digest, Sha256};

/// How long a file is kept for a message that is still to come.
pub const WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// How much of the disk files leave free. The logs are likely on the same
/// one: files alone never keep a message from being written.
pub const SPARE: u64 = 1 << 30;

const TMP: &str = "tmp";

/// The folder. A clone is the same one.
#[derive(Debug, Clone)]
pub struct Folder(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    root: PathBuf,
    /// The name of the next file in `tmp`.
    next: AtomicU64,
    /// Held while a file takes its place, and while an old one goes, so that
    /// one sent again in that moment stays.
    changing: Mutex<()>,
}

/// A file whose bytes are still coming. Dropped before it is kept, it leaves
/// nothing.
#[derive(Debug)]
pub struct Incoming {
    file: File,
    path: PathBuf,
    hash: Sha256,
    size: u64,
}

impl Incoming {
    /// Adds `bytes` to it, if there is still room: others may be coming too.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        room(&self.path, bytes.len() as u64)?;
        self.file.write_all(bytes).map_err(storage)?;
        self.hash.update(bytes);
        self.size += bytes.len() as u64;
        Ok(())
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        // It is not there any more if it was kept.
        let _ = fs::remove_file(&self.path);
    }
}

/// Refuses `size` more bytes at `path` if they would leave too little free.
fn room(path: &Path, size: u64) -> Result<(), Fault> {
    let free = fs4::available_space(path).map_err(storage)?;
    if free.checked_sub(size).is_some_and(|left| left >= SPARE) {
        return Ok(());
    }
    Err(Fault::new(Code::NoRoom, "too little room left for files"))
}

fn storage(e: io::Error) -> Fault {
    Fault::new(Code::Storage, format!("the files: {e}"))
}

impl Folder {
    /// The folder at `root`, made if there is none, for this process alone.
    /// What an earlier one had not finished is cleared away.
    pub fn open(root: &Path) -> Result<Folder, StoreError> {
        let tmp = root.join(TMP);
        let cleared = match fs::remove_dir_all(&tmp) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => fs::create_dir_all(&tmp),
        };
        cleared.map_err(|e| StoreError(format!("{}: {e}", root.display())))?;
        Ok(Folder(Arc::new(Inner {
            root: root.to_owned(),
            next: AtomicU64::new(0),
            changing: Mutex::new(()),
        })))
    }

    /// Asks the disk, off the async threads.
    fn ask<'a, T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Inner) -> io::Result<T> + Send + 'static,
    ) -> Answer<'a, T> {
        let folder = self.0.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || ask(&folder))
                .await
                .map_err(io::Error::other)
                .flatten()
                .map_err(|e| StoreError(format!("the files: {e}")))
        })
    }

    /// Begins a file of `size` bytes, if there is room for it.
    pub async fn begin(&self, size: u64) -> Result<Incoming, Fault> {
        let begun = self.ask(move |folder| {
            if let Err(fault) = room(&folder.root, size) {
                return Ok(Err(fault));
            }
            let name = folder.next.fetch_add(1, Ordering::Relaxed);
            let path = folder.root.join(TMP).join(name.to_string());
            Ok(Ok(Incoming {
                file: File::create_new(&path)?,
                path,
                hash: Sha256::new(),
                size: 0,
            }))
        });
        begun
            .await
            .map_err(|e| Fault::new(Code::Storage, e.to_string()))?
    }

    /// Keeps a file whose bytes are all there. It is on disk when this
    /// returns.
    pub async fn keep(&self, of: &ConversationId, file: Incoming) -> Result<Bytes, StoreError> {
        let of = of.clone();
        self.ask(move |folder| {
            file.file.sync_all()?;
            let id = FileId::of(file.hash.clone());
            let place = folder.place(&of, &id);
            let _changing = folder.changing();
            let dir = place.parent().expect("a conversation's folder");
            match fs::create_dir(dir) {
                Ok(()) => sync_dir(dir)?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            // Over the one that is there, which is the same but older.
            fs::rename(&file.path, &place)?;
            sync_dir(&place)?;
            Ok(Bytes {
                file: id,
                size: file.size,
            })
        })
        .await
    }

    /// The file, to read, and how many bytes it has.
    pub async fn read(
        &self,
        of: &ConversationId,
        file: &FileId,
    ) -> Result<Option<(File, u64)>, StoreError> {
        let (of, file) = (of.clone(), file.clone());
        self.ask(move |folder| {
            there(File::open(folder.place(&of, &file)))?
                .map(|file| file.metadata().map(|m| (file, m.len())))
                .transpose()
        })
        .await
    }
}

impl Inner {
    /// Where a file is. Both ids are made of letters, digits and `_` alone.
    fn place(&self, of: &ConversationId, file: &FileId) -> PathBuf {
        self.root.join(of.as_str()).join(file.as_str())
    }

    fn changing(&self) -> std::sync::MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Files for Folder {
    fn size<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, Option<u64>> {
        let (of, file) = (of.clone(), file.clone());
        self.ask(move |folder| {
            let found = there(fs::metadata(folder.place(&of, &file)))?;
            Ok(found.map(|found| found.len()))
        })
    }

    fn old(&self) -> Answer<'_, Vec<(ConversationId, FileId)>> {
        self.ask(|folder| {
            let mut old = Vec::new();
            for dir in fs::read_dir(&folder.root)? {
                let dir = dir?;
                // `tmp`, or nothing of kuri-dot's.
                let Some(of) = named::<ConversationId>(&dir) else {
                    continue;
                };
                for file in fs::read_dir(dir.path())? {
                    let file = file?;
                    if let Some(id) = named::<FileId>(&file)
                        && is_old(&file.path())?
                    {
                        old.push((of.clone(), id));
                    }
                }
            }
            Ok(old)
        })
    }

    fn remove<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, ()> {
        let (of, file) = (of.clone(), file.clone());
        self.ask(move |folder| {
            let place = folder.place(&of, &file);
            let _changing = folder.changing();
            if is_old(&place)? {
                fs::remove_file(&place)?;
            }
            Ok(())
        })
    }
}

/// What an entry of a folder is the name of, if it is that.
fn named<T: std::str::FromStr>(entry: &fs::DirEntry) -> Option<T> {
    entry.file_name().to_str()?.parse().ok()
}

/// Whether the file was sent longer than [`WAIT`] ago. One that is gone is
/// not, nor one from later than the clock says it is.
fn is_old(path: &Path) -> io::Result<bool> {
    let Some(found) = there(fs::metadata(path))? else {
        return Ok(false);
    };
    Ok(found.modified()?.elapsed().is_ok_and(|age| age > WAIT))
}

fn there<T>(found: io::Result<T>) -> io::Result<Option<T>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Syncs the folder `path` is in, so that a rename or a removal in it is
/// on disk.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn talk() -> ConversationId {
        ConversationId::direct(&"ana".parse().unwrap(), &"bo".parse().unwrap())
    }

    async fn put(folder: &Folder, bytes: &[u8]) -> Bytes {
        let mut file = folder.begin(bytes.len() as u64).await.unwrap();
        file.write(bytes).unwrap();
        folder.keep(&talk(), file).await.unwrap()
    }

    /// Makes the file as old as `age`.
    fn sent(folder: &Folder, file: &Bytes, age: Duration) {
        let place = folder.0.place(&talk(), &file.file);
        let file = File::options().write(true).open(place).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    #[tokio::test]
    async fn a_file_is_there_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let abc = put(&folder, b"abc").await;
        assert_eq!(
            abc.file.as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(folder.size(&talk(), &abc.file).await.unwrap(), Some(3));
        let mut dropped = folder.begin(9).await.unwrap();
        dropped.write(b"half").unwrap();
        drop(dropped);
        let tmp = dir.path().join(TMP);
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);

        // One that a program was stopped in is gone at the next start, and
        // those that were whole are not.
        fs::write(tmp.join("0"), "half").unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
        assert_eq!(folder.size(&talk(), &abc.file).await.unwrap(), Some(3));
    }

    #[tokio::test]
    async fn files_leave_some_of_the_disk_free() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let free = fs4::available_space(dir.path()).unwrap();
        // Others write to this disk meanwhile, though not half as much.
        for size in [u64::MAX, free, free - SPARE / 2] {
            let refused = folder.begin(size).await.unwrap_err();
            assert_eq!(refused.code, Code::NoRoom);
        }
        assert_eq!(fs::read_dir(dir.path().join(TMP)).unwrap().count(), 0);
        assert_eq!(room(dir.path(), 0), Ok(()));
    }

    #[tokio::test]
    async fn an_old_file_goes_unless_it_was_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let (one, two) = (put(&folder, b"1").await, put(&folder, b"2").await);
        assert_eq!(folder.old().await.unwrap(), []);
        sent(&folder, &one, WAIT + Duration::from_secs(9));
        sent(&folder, &two, WAIT - Duration::from_secs(9));
        assert_eq!(folder.old().await.unwrap(), [(talk(), one.file.clone())]);

        put(&folder, b"1").await;
        folder.remove(&talk(), &one.file).await.unwrap();
        assert_eq!(folder.size(&talk(), &one.file).await.unwrap(), Some(1));
        sent(&folder, &one, WAIT + Duration::from_secs(9));
        folder.remove(&talk(), &one.file).await.unwrap();
        assert_eq!(folder.size(&talk(), &one.file).await.unwrap(), None);
        folder.remove(&talk(), &one.file).await.unwrap();
    }
}
