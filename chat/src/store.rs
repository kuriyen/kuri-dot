//! Where the logs are kept. Chat asks three things of its host's storage and
//! no more, so that a log engine, an embedded database and a server's can
//! each do it.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::Poll;

use tokio::sync::watch;

/// What a [`Store`] answers with, boxed so that a store can be chosen when
/// the program runs.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, StoreError>> + Send + 'a>>;

/// The storage failed. Nothing is known of what was asked, a write included:
/// it may be there, and is asked for again under the same id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

/// One entry as a store keeps it: it never looks inside `body`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub number: u64,
    /// The writer's name for it, one of a kind in its log.
    pub id: String,
    pub body: String,
}

/// A log that changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The store's number for the log's latest change, later than that of
    /// every change before it in any log.
    pub change: u64,
    pub log: String,
}

/// Numbered logs, only ever appended to.
pub trait Store: Send + Sync {
    /// Appends `body` to `log` under the writer's `id` and answers with its
    /// number: 1 for a log's first entry, each the one after the one before.
    /// A log is made by its first entry.
    ///
    /// If the log has an entry of that `id`, nothing is written and the
    /// answer is that one's number, whatever its body: whoever asks compares.
    ///
    /// It is on disk before this returns, and the number is taken in the
    /// transaction that writes the entry: whoever reads 8 has been able to
    /// read 7.
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64>;

    /// Up to `limit` entries of `log` after `after`, oldest first; none for
    /// a log that is not there.
    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>>;

    /// Up to `limit` of the logs that changed after `after`, the one that
    /// has waited longest first, each once however often it changed.
    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>>;

    /// Answers once some log has changed after `after`: at once if one has
    /// already. It may answer for nothing, and it may miss what another
    /// process wrote, so whoever waits asks for the changes themselves, and
    /// asks now and then without being told.
    fn changed(&self, after: u64) -> Answer<'_, ()>;
}

/// A store that forgets everything with its process, for tests.
#[derive(Debug, Default)]
pub struct Memory {
    logs: Mutex<Logs>,
    /// The latest change's number, for whoever waits for the next.
    latest: watch::Sender<u64>,
}

#[derive(Debug, Default)]
struct Logs {
    logs: BTreeMap<String, Log>,
    change: u64,
}

#[derive(Debug, Default)]
struct Log {
    change: u64,
    rows: Vec<Row>,
}

impl Memory {
    fn logs(&self) -> std::sync::MutexGuard<'_, Logs> {
        self.logs.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Store for Memory {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        Box::pin(async move {
            let mut logs = self.logs();
            let change = logs.change + 1;
            let log = logs.logs.entry(log.to_owned()).or_default();
            if let Some(row) = log.rows.iter().find(|row| row.id == id) {
                return Ok(row.number);
            }
            let number = log.rows.len() as u64 + 1;
            log.rows.push(Row {
                number,
                id: id.to_owned(),
                body: body.to_owned(),
            });
            log.change = change;
            logs.change = change;
            self.latest.send_replace(change);
            Ok(number)
        })
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        Box::pin(async move {
            Ok(self.logs().logs.get(log).map_or_else(Vec::new, |log| {
                log.rows
                    .iter()
                    .filter(|row| row.number > after)
                    .take(limit)
                    .cloned()
                    .collect()
            }))
        })
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        Box::pin(async move {
            let mut changes: Vec<Change> = self
                .logs()
                .logs
                .iter()
                .filter(|(_, log)| log.change > after)
                .map(|(name, log)| Change {
                    change: log.change,
                    log: name.clone(),
                })
                .collect();
            changes.sort_by_key(|change| change.change);
            changes.truncate(limit);
            Ok(changes)
        })
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        Box::pin(later(self.latest.subscribe(), after))
    }
}

/// Answers once the number in `latest` is over `after`: [`Store::changed`]
/// for a store that keeps its latest change's number in a channel.
pub async fn later(mut latest: watch::Receiver<u64>, after: u64) -> Result<(), StoreError> {
    latest
        .wait_for(|&change| change > after)
        .await
        .map(|_| ())
        .map_err(|_| StoreError("the store was closed".into()))
}

/// What every [`Store`] must do, for the tests of each. `store` is empty.
///
/// Panics at the first thing it does not do.
pub async fn check(store: &dyn Store) {
    let none: [Row; 0] = [];
    assert_eq!(store.read("a", 0, 9).await.unwrap(), none);
    assert_eq!(store.changes(0, 9).await.unwrap(), []);

    assert_eq!(store.append("a", "x", "one").await.unwrap(), 1);
    assert_eq!(store.append("a", "y", "two").await.unwrap(), 2);
    // Each log has its own numbers and its own ids.
    assert_eq!(store.append("b", "x", "other").await.unwrap(), 1);
    let before = store.changes(0, 9).await.unwrap();

    // An id already there writes nothing, whatever the body.
    assert_eq!(store.append("a", "x", "again").await.unwrap(), 1);
    assert_eq!(store.changes(0, 9).await.unwrap(), before);

    let row = |number, id: &str, body: &str| Row {
        number,
        id: id.into(),
        body: body.into(),
    };
    let (one, two) = (row(1, "x", "one"), row(2, "y", "two"));
    assert_eq!(
        store.read("a", 0, 9).await.unwrap(),
        [one.clone(), two.clone()]
    );
    assert_eq!(store.read("a", 0, 1).await.unwrap(), [one]);
    assert_eq!(store.read("a", 1, 9).await.unwrap(), [two]);
    assert_eq!(store.read("a", u64::MAX, 9).await.unwrap(), none);

    let logs = |changes: &[Change]| changes.iter().map(|c| c.log.clone()).collect::<Vec<_>>();
    assert_eq!(logs(&before), ["a", "b"]);
    let first = store.changes(0, 1).await.unwrap();
    assert_eq!(first, before[..1]);
    assert_eq!(
        store.changes(first[0].change, 9).await.unwrap(),
        before[1..]
    );
    // Changed again, a log is told of once, at its latest change.
    store.append("a", "z", "three").await.unwrap();
    let now = store.changes(0, 9).await.unwrap();
    assert_eq!(logs(&now), ["b", "a"]);
    assert_eq!(store.changes(before[1].change, 9).await.unwrap(), now[1..]);
    assert_eq!(store.changes(now[1].change, 9).await.unwrap(), []);
    assert_eq!(store.changes(u64::MAX, 9).await.unwrap(), []);

    // Who waits is told of the next change, and at once of an earlier one.
    store.changed(0).await.unwrap();
    store.changed(now[0].change).await.unwrap();
    let mut next = store.changed(now[1].change);
    std::future::poll_fn(|cx| {
        assert!(next.as_mut().poll(cx).is_pending(), "nothing has changed");
        Poll::Ready(())
    })
    .await;
    store.append("b", "y", "more").await.unwrap();
    next.await.unwrap();
}
