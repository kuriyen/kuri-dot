//! Where the bytes of files are kept: beside the logs, which hold only what
//! a message says of a file. How the bytes come and go is the host's; chat
//! asks whether they are there, and says which are no longer wanted.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::blocks::Bytes;
use crate::id::{ConversationId, FileId};
use crate::store::Answer;

/// Files, each kept for one conversation: that someone may read a file in
/// one says nothing of another that has the same.
pub trait Files: Send + Sync {
    /// How many bytes the file has, if the conversation has it.
    fn size<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, Option<u64>>;

    /// The files that have been here for so long that the message they were
    /// sent for, if there is to be one, has been written: a day, say.
    fn old(&self) -> Answer<'_, Vec<(ConversationId, FileId)>>;

    /// Removes the file, unless it was sent again since [`Files::old`] named
    /// it. One that is not there is removed already.
    fn remove<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, ()>;
}

/// The files' names and sizes and nothing else, for tests. Each is old once
/// [`Memory::age`] is called after it came.
#[derive(Debug, Default)]
pub struct Memory(Mutex<BTreeMap<(ConversationId, FileId), (u64, bool)>>);

impl Memory {
    pub fn put(&self, of: &ConversationId, Bytes { file, size }: &Bytes) {
        let mut files = self.0.lock().unwrap();
        files.insert((of.clone(), file.clone()), (*size, false));
    }

    pub fn age(&self) {
        for (_, old) in self.0.lock().unwrap().values_mut() {
            *old = true;
        }
    }
}

impl Files for Memory {
    fn size<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, Option<u64>> {
        Box::pin(async move {
            let files = self.0.lock().unwrap();
            Ok(files
                .get(&(of.clone(), file.clone()))
                .map(|(size, _)| *size))
        })
    }

    fn old(&self) -> Answer<'_, Vec<(ConversationId, FileId)>> {
        Box::pin(async move {
            let files = self.0.lock().unwrap();
            let old = files.iter().filter(|(_, (_, old))| *old);
            Ok(old.map(|(name, _)| name.clone()).collect())
        })
    }

    fn remove<'a>(&'a self, of: &'a ConversationId, file: &'a FileId) -> Answer<'a, ()> {
        Box::pin(async move {
            let mut files = self.0.lock().unwrap();
            let name = (of.clone(), file.clone());
            if files.get(&name).is_some_and(|(_, old)| *old) {
                files.remove(&name);
            }
            Ok(())
        })
    }
}
