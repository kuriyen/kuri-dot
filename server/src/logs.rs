//! Logs in an embedded SQLite file, behind [`kuri_dot_log::Store`]: chat's
//! in one of its own, the calendars' in another and the notes' in a third.
//!
//! None is the household's file: they are written at different paces and
//! by different rules. A backup takes all of them, and any of these can be
//! put back from a copy without the household's. The household is not to be
//! put back to a time before theirs: it would no longer know every name it
//! has given, and whoever was given one again would be in the conversations
//! of the person who had it first, and have their calendars and notes.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use kuri_dot_log::store::{self, Answer, Change, Row};
use kuri_dot_log::{Store, StoreError};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use tokio::sync::watch;

/// Logs in a SQLite file.
#[derive(Debug, Clone)]
pub struct Logs {
    db: Arc<Mutex<Connection>>,
    /// The latest change this process knows of, for whoever waits for the
    /// next. What another process writes to the file is not heard here.
    latest: Arc<watch::Sender<u64>>,
}

/// The layout this version writes, kept in SQLite's `user_version`.
///
/// It covers what an entry may say as well as the tables: a kuri-dot that
/// does not know a kind of entry cannot read a log past it.
const LAYOUT: i64 = 1;

fn layout(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA user_version", [], |r| r.get(0))
}

impl Logs {
    /// The logs at `path`, made if there are none.
    pub fn open(path: &Path) -> Result<Logs, StoreError> {
        let failed = |e: rusqlite::Error| StoreError(format!("{}: {e}", path.display()));
        let db = Connection::open(path).map_err(failed)?;
        // Read before anything is written, so a file this version does not
        // know is left exactly as it was.
        let layout = layout(&db).map_err(failed)?;
        if layout > LAYOUT {
            return Err(StoreError(format!(
                "{}: the logs' layout is {layout}, newer than this kuri-dot's {LAYOUT}",
                path.display()
            )));
        }
        Logs::start(db).map_err(failed)
    }

    /// Logs kept only in memory, for tests.
    pub fn in_memory() -> Logs {
        Connection::open_in_memory()
            .and_then(Logs::start)
            .expect("a new layout in memory")
    }

    fn start(db: Connection) -> rusqlite::Result<Logs> {
        let layout = layout(&db)?;
        // FULL: a commit is on disk, not only in the write-ahead log's
        // buffers, before append returns.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        if layout == 0 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE log (
                     key INTEGER PRIMARY KEY,
                     name TEXT NOT NULL UNIQUE,
                     -- The number of its newest entry.
                     newest INTEGER NOT NULL,
                     -- Its latest change, numbered across all logs.
                     change INTEGER NOT NULL UNIQUE
                 );
                 CREATE TABLE entry (
                     log INTEGER NOT NULL REFERENCES log (key),
                     number INTEGER NOT NULL CHECK (number > 0),
                     id TEXT NOT NULL,
                     body TEXT NOT NULL,
                     PRIMARY KEY (log, number),
                     UNIQUE (log, id)
                 );
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        let latest: i64 =
            db.query_row("SELECT coalesce(max(change), 0) FROM log", [], |r| r.get(0))?;
        Ok(Logs {
            db: Arc::new(Mutex::new(db)),
            latest: Arc::new(watch::Sender::new(latest as u64)),
        })
    }

    /// Runs `ask` off the async threads: a write waits until it is on disk.
    fn run<'a, T: Send + 'static>(
        &self,
        ask: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Answer<'a, T> {
        let db = self.db.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut db: MutexGuard<Connection> = db.lock().unwrap_or_else(|p| p.into_inner());
                ask(&mut db)
            })
            .await
            .map_err(|e| StoreError(format!("the logs: the call stopped: {e}")))?
            .map_err(|e| StoreError(format!("the logs: {e}")))
        })
    }
}

impl Store for Logs {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        let (log, id, body) = (log.to_owned(), id.to_owned(), body.to_owned());
        let latest = self.latest.clone();
        self.run(move |db| {
            let (number, change) = append(db, &log, &id, &body)?;
            // Here, still holding the file, so that it only ever grows, and
            // is told even if whoever asked has gone.
            if let Some(change) = change {
                latest.send_replace(change);
            }
            Ok(number)
        })
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        let log = log.to_owned();
        self.run(move |db| {
            db.prepare_cached(
                "SELECT number, id, body FROM entry
                 WHERE log = (SELECT key FROM log WHERE name = ?1) AND number > ?2
                 ORDER BY number LIMIT ?3",
            )?
            .query_map(params![log, stored(after), limit as i64], |r| {
                Ok(Row {
                    number: r.get::<_, i64>(0)? as u64,
                    id: r.get(1)?,
                    body: r.get(2)?,
                })
            })?
            .collect()
        })
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        self.run(move |db| {
            db.prepare_cached(
                "SELECT change, name FROM log WHERE change > ?1 ORDER BY change LIMIT ?2",
            )?
            .query_map(params![stored(after), limit as i64], |r| {
                Ok(Change {
                    change: r.get::<_, i64>(0)? as u64,
                    log: r.get(1)?,
                })
            })?
            .collect()
        })
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        Box::pin(store::later(self.latest.subscribe(), after))
    }
}

/// The entry's number, and the change's if it was not there already.
fn append(
    db: &mut Connection,
    log: &str,
    id: &str,
    body: &str,
) -> rusqlite::Result<(u64, Option<u64>)> {
    // Immediate: what is read here decides what is written, so no one else
    // writes between the two, another process included.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found: Option<(i64, i64)> = tx
        .prepare_cached("SELECT key, newest FROM log WHERE name = ?1")?
        .query_row([log], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((key, _)) = found {
        let there: Option<i64> = tx
            .prepare_cached("SELECT number FROM entry WHERE log = ?1 AND id = ?2")?
            .query_row(params![key, id], |r| r.get(0))
            .optional()?;
        if let Some(number) = there {
            return Ok((number as u64, None));
        }
    }
    let change: i64 = tx.query_row("SELECT coalesce(max(change), 0) + 1 FROM log", [], |r| {
        r.get(0)
    })?;
    let (key, number) = match found {
        Some((key, newest)) => {
            tx.execute(
                "UPDATE log SET newest = ?2, change = ?3 WHERE key = ?1",
                params![key, newest + 1, change],
            )?;
            (key, newest + 1)
        }
        None => {
            tx.execute(
                "INSERT INTO log (name, newest, change) VALUES (?1, 1, ?2)",
                params![log, change],
            )?;
            (tx.last_insert_rowid(), 1)
        }
    };
    tx.execute(
        "INSERT INTO entry (log, number, id, body) VALUES (?1, ?2, ?3, ?4)",
        params![key, number, id, body],
    )?;
    tx.commit()?;
    Ok((number as u64, Some(change as u64)))
}

/// SQLite's integers end where half of `u64`'s do; no number gets there.
fn stored(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn it_does_what_a_store_must() {
        kuri_dot_log::store::check(&Logs::in_memory()).await;
        let dir = tempfile::tempdir().unwrap();
        kuri_dot_log::store::check(&Logs::open(&dir.path().join("chat.sqlite")).unwrap()).await;
    }

    #[tokio::test]
    async fn the_logs_outlive_their_process() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let logs = Logs::open(&path).unwrap();
        logs.append("a", "x", "one").await.unwrap();
        let changes = logs.changes(0, 9).await.unwrap();
        drop(logs);
        let logs = Logs::open(&path).unwrap();
        assert_eq!(logs.read("a", 0, 9).await.unwrap()[0].body, "one");
        assert_eq!(logs.changes(0, 9).await.unwrap(), changes);
        assert_eq!(logs.append("a", "y", "two").await.unwrap(), 2);
    }

    /// Two processes on one file, as two connections are.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_writers_leave_no_gap_and_no_twin() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        let (one, two) = (Logs::open(&path).unwrap(), Logs::open(&path).unwrap());
        for n in 0..25 {
            let (a, b) = (format!("a{n}"), format!("b{n}"));
            let both = format!("t{n}");
            let (w, x, y, z) = tokio::join!(
                one.append("l", &a, ""),
                two.append("l", &b, ""),
                one.append("l", &both, ""),
                two.append("l", &both, ""),
            );
            assert_ne!(w.unwrap(), x.unwrap());
            assert_eq!(y.unwrap(), z.unwrap());
        }
        let numbers: Vec<u64> = one
            .read("l", 0, 1000)
            .await
            .unwrap()
            .iter()
            .map(|row| row.number)
            .collect();
        assert_eq!(numbers, Vec::from_iter(1..=75));
    }

    #[test]
    fn a_newer_layout_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.sqlite");
        Connection::open(&path)
            .unwrap()
            .execute_batch("PRAGMA user_version = 2;")
            .unwrap();
        let refused = Logs::open(&path).unwrap_err();
        let says = ": the logs' layout is 2, newer than this kuri-dot's 1";
        assert!(refused.0.ends_with(says), "{refused}");
    }
}
