//! Logs folded, and kept up with a store that has other writers.

use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use tokio::sync::Mutex;

use crate::store::{Change, Row, Store, StoreError};

/// How much is read from the store at a time.
const ROWS: usize = 500;

/// What logs are folded into.
pub trait Fold: Default + Send + Sync {
    /// The number of the last row folded of `log`, 0 before its first; none
    /// if it is not to be read: another's, or one that was set aside.
    fn newest(&self, log: &str) -> Option<u64>;

    /// Folds `rows`, the next of the log that changed; none, if it was folded
    /// already as far as it is.
    fn rows(&mut self, change: &Change, rows: &[Row]);
}

/// The logs of a store folded into `F`, brought up to the store's newest
/// change whenever that is asked for.
pub struct Logs<F> {
    store: Arc<dyn Store>,
    /// Held to work something out and never while the store is asked, so
    /// that nobody waits here for a disk.
    folded: RwLock<Folded<F>>,
    /// How many times folding has begun, and held while it is done, the last
    /// that ended well.
    begun: AtomicU64,
    ended: Mutex<u64>,
}

/// What the logs come to, up to a change of the store.
#[derive(Debug, Default)]
pub struct Folded<F> {
    /// The store's newest change folded.
    pub change: u64,
    of: F,
}

impl<F> Deref for Folded<F> {
    type Target = F;

    fn deref(&self) -> &F {
        &self.of
    }
}

impl<F: Fold> Logs<F> {
    pub fn new(store: Arc<dyn Store>) -> Logs<F> {
        Logs {
            store,
            folded: RwLock::default(),
            begun: AtomicU64::new(0),
            ended: Mutex::default(),
        }
    }

    pub fn store(&self) -> &dyn Store {
        &*self.store
    }

    /// What was folded last. Not to be held while anything is waited for.
    pub fn folded(&self) -> RwLockReadGuard<'_, Folded<F>> {
        self.folded.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn folding(&self) -> RwLockWriteGuard<'_, Folded<F>> {
        self.folded.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends to a log and folds what is in the logs then.
    pub async fn append(&self, log: &str, id: &str, body: &str) -> Result<(), StoreError> {
        self.store.append(log, id, body).await?;
        self.follow().await
    }

    /// Folds every log as far as the store had it when this was called, or
    /// further. Many who ask at once are answered by one look at the store:
    /// whoever waited while one began and ended has what they came for.
    pub async fn follow(&self) -> Result<(), StoreError> {
        let before = self.begun.load(Ordering::SeqCst);
        let mut ended = self.ended.lock().await;
        if *ended > before {
            return Ok(());
        }
        let this = self.begun.fetch_add(1, Ordering::SeqCst) + 1;
        self.fold().await?;
        *ended = this;
        Ok(())
    }

    /// Only one of these runs at a time.
    async fn fold(&self) -> Result<(), StoreError> {
        loop {
            let after = self.folded().change;
            let changes = self.store.changes(after, ROWS).await?;
            let all = changes.len() < ROWS;
            for change in changes {
                self.fold_log(&change).await?;
                self.folding().change = change.change;
            }
            if all {
                return Ok(());
            }
        }
    }

    async fn fold_log(&self, change: &Change) -> Result<(), StoreError> {
        loop {
            let Some(newest) = self.folded().newest(&change.log) else {
                return Ok(());
            };
            let rows = self.store.read(&change.log, newest, ROWS).await?;
            self.folding().of.rows(change, &rows);
            if rows.len() < ROWS {
                return Ok(());
            }
        }
    }
}
