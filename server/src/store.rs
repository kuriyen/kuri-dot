//! Where the household's log is kept: an embedded SQLite file, behind
//! [`Log`], so nothing above it depends on SQLite.
//!
//! The log is only ever appended to, one numbered entry at a time, each
//! number the one after the newest. An entry is written whole or not at
//! all, and is on disk before [`Log::append`] returns: a change setup was
//! told is written is never lost to a crash.

use std::path::Path;

use rusqlite::{Connection, params};

use crate::fault::{Code, Fault};
use crate::household::Change;

/// One entry of the log.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    /// Its number: 1 for the first, each the one after the one before.
    pub number: u64,
    /// When it was written, in Unix seconds, as kuri-dot's clock said.
    pub at: u64,
    pub change: Change,
}

/// The household's log.
pub trait Log: Send {
    /// The newest entry's number; 0 for an empty log.
    fn newest(&self) -> Result<u64, Fault>;

    /// Appends `entry`, whose number must be the one after the newest.
    fn append(&mut self, entry: &Entry) -> Result<(), Fault>;

    /// Up to `limit` entries after `after`, oldest first.
    fn after(&self, after: u64, limit: usize) -> Result<Vec<Entry>, Fault>;
}

/// The log in a SQLite file.
#[derive(Debug)]
pub struct Sqlite {
    db: Connection,
}

/// The layout this version writes, kept in SQLite's `user_version`.
const LAYOUT: i64 = 1;

impl Sqlite {
    /// The log at `path`, made if there is none.
    pub fn open(path: &Path) -> Result<Sqlite, Fault> {
        let db = Connection::open(path).map_err(|e| storage(path, e))?;
        Sqlite::start(db).map_err(|e| storage(path, e))
    }

    /// A log kept only in memory, for tests.
    pub fn in_memory() -> Sqlite {
        Sqlite::start(Connection::open_in_memory().expect("an in-memory database"))
            .expect("a new layout")
    }

    fn start(db: Connection) -> rusqlite::Result<Sqlite> {
        // The layout is read before anything is written, so a file this
        // version does not know is left exactly as it was.
        let layout: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if layout > LAYOUT {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "the log's layout is {layout}, newer than this kuri-dot's {LAYOUT}"
            )));
        }
        // FULL: a commit is on disk, not only in the write-ahead log's
        // buffers, before append returns.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")?;
        if layout == 0 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE household (
                     number INTEGER PRIMARY KEY CHECK (number > 0),
                     at INTEGER NOT NULL,
                     change TEXT NOT NULL
                 );
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        Ok(Sqlite { db })
    }
}

impl Log for Sqlite {
    fn newest(&self) -> Result<u64, Fault> {
        self.db
            .query_row("SELECT max(number) FROM household", [], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .map(|n| n.unwrap_or(0) as u64)
            .map_err(failed)
    }

    fn append(&mut self, entry: &Entry) -> Result<(), Fault> {
        let change = serde_json::to_string(&entry.change).expect("a change serializes");
        let tx = self.db.transaction().map_err(failed)?;
        let newest: Option<i64> = tx
            .query_row("SELECT max(number) FROM household", [], |r| r.get(0))
            .map_err(failed)?;
        let next = newest.unwrap_or(0) as u64 + 1;
        if entry.number != next {
            return Err(Fault::new(
                Code::Moved,
                format!("the next number is {next}, not {}", entry.number),
            ));
        }
        tx.execute(
            "INSERT INTO household (number, at, change) VALUES (?1, ?2, ?3)",
            params![entry.number as i64, entry.at as i64, change],
        )
        .map_err(failed)?;
        tx.commit().map_err(failed)
    }

    fn after(&self, after: u64, limit: usize) -> Result<Vec<Entry>, Fault> {
        let mut rows = self
            .db
            .prepare_cached(
                "SELECT number, at, change FROM household WHERE number > ?1
                 ORDER BY number LIMIT ?2",
            )
            .map_err(failed)?;
        let rows = rows
            .query_map(
                params![after.min(i64::MAX as u64) as i64, limit as i64],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(failed)?;
        rows.map(|row| {
            let (number, at, change) = row.map_err(failed)?;
            let change = serde_json::from_str(&change).map_err(|e| {
                Fault::new(
                    Code::Storage,
                    format!("entry {number} of the log cannot be read: {e}"),
                )
            })?;
            Ok(Entry {
                number: number as u64,
                at: at as u64,
                change,
            })
        })
        .collect()
    }
}

/// The entry numbered `number`, if the log has it.
pub fn entry(log: &dyn Log, number: u64) -> Result<Option<Entry>, Fault> {
    if number == 0 {
        return Ok(None);
    }
    Ok(log
        .after(number - 1, 1)?
        .into_iter()
        .next()
        .filter(|e| e.number == number))
}

fn failed(e: rusqlite::Error) -> Fault {
    Fault::new(Code::Storage, format!("the household's log: {e}"))
}

fn storage(path: &Path, e: rusqlite::Error) -> Fault {
    Fault::new(Code::Storage, format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_n(number: u64) -> Entry {
        Entry {
            number,
            at: 1000 + number,
            change: Change::AddService {
                service: format!("s{number}").parse().unwrap(),
            },
        }
    }

    #[test]
    fn entries_are_numbered_one_after_another() {
        let mut log = Sqlite::in_memory();
        assert_eq!(log.newest().unwrap(), 0);
        assert_eq!(log.append(&entry_n(2)).unwrap_err().code, Code::Moved);
        log.append(&entry_n(1)).unwrap();
        log.append(&entry_n(2)).unwrap();
        assert_eq!(log.append(&entry_n(2)).unwrap_err().code, Code::Moved);
        assert_eq!(log.newest().unwrap(), 2);
        assert_eq!(log.after(0, 10).unwrap(), [entry_n(1), entry_n(2)]);
        assert_eq!(log.after(1, 10).unwrap(), [entry_n(2)]);
        assert_eq!(log.after(0, 1).unwrap(), [entry_n(1)]);
        assert_eq!(entry(&log, 2).unwrap(), Some(entry_n(2)));
        assert_eq!(entry(&log, 3).unwrap(), None);
        assert_eq!(entry(&log, 0).unwrap(), None);
    }

    #[test]
    fn the_log_outlives_its_process() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("household.sqlite");
        {
            let mut log = Sqlite::open(&path).unwrap();
            log.append(&entry_n(1)).unwrap();
        }
        let log = Sqlite::open(&path).unwrap();
        assert_eq!(log.after(0, 10).unwrap(), [entry_n(1)]);
    }

    #[test]
    fn a_newer_layout_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("household.sqlite");
        Connection::open(&path)
            .unwrap()
            .execute_batch("PRAGMA user_version = 2;")
            .unwrap();
        let fault = Sqlite::open(&path).unwrap_err();
        assert_eq!(fault.code, Code::Storage);
        assert!(fault.detail.contains("newer"), "{}", fault.detail);
        // Left as it was: still not in WAL mode, and no sidecar files.
        let mode: String = Connection::open(&path)
            .unwrap()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
        assert!(!dir.path().join("household.sqlite-wal").exists());
    }
}
