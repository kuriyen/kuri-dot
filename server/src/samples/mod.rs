//! Writes `samples/`: what each app is asked and what it answers, byte for
//! byte, for clients that read and write the contract in another language.
//!
//! Every sample is of an app that ran: it was asked this, and answered that.
//! The clock and the ids are the test's own, so the bytes are the same each
//! time, and the test fails when they are no longer what is kept. After a
//! deliberate change to the contract, write them again:
//!
//! `KURI_DOT_BLESS=1 cargo test -p kuri-dot --lib samples`

mod calendar;
mod chat;
mod note;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kuri_dot_log::Dot;
use kuri_link::{Caller, Duplex, NodeKey, Origin, Service, Value, from_value, to_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncReadExt, DuplexStream};

use crate::household::Change;
use crate::service::WriteArgs;
use crate::store::Sqlite;

pub use crate::service::Dot as Books;

/// 2026-01-01, in Unix milliseconds. The clock moves a second each time it
/// is looked at.
const START: u64 = 1_767_225_600_000;

pub fn clock() -> impl Fn() -> u64 + Send + Sync + 'static {
    let clock = AtomicU64::new(START);
    move || clock.fetch_add(1000, Ordering::Relaxed)
}

/// The samples, by the names of their files.
type Samples = BTreeMap<String, Vec<u8>>;

pub fn cbor(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    ciborium::into_writer(value, &mut bytes).unwrap();
    bytes
}

pub fn text(s: &str) -> Value {
    Value::Text(s.into())
}

pub fn dot(name: &str) -> Dot {
    name.parse().unwrap()
}

pub fn caller(claims: Vec<(&str, Value)>) -> Caller {
    Caller {
        origin: Origin::Peer(NodeKey::from_bytes(&[7; 32]).public()),
        claims: Value::Map(claims.into_iter().map(|(k, v)| (text(k), v)).collect()),
    }
}

/// `name` as the gateway says who they are: setup, ana's agent, or a person
/// at the app.
pub fn who(name: &str) -> Caller {
    match name {
        "setup" => caller(vec![("service", text(name)), ("role", text("service"))]),
        "helper" => caller(vec![
            ("agent", text(name)),
            ("for", text("ana")),
            ("role", text("agent")),
        ]),
        _ => caller(vec![
            ("person", text(name)),
            ("role", text("app")),
            ("household", Value::Bool(true)),
        ]),
    }
}

/// The home, and one of its apps, which writes the samples of itself.
pub struct Home<S> {
    household: Books,
    pub changes: u64,
    app: &'static str,
    pub service: Arc<S>,
    pub samples: Samples,
}

impl<S: Service> Home<S> {
    /// ana, an owner, with her agent helper; bo; and cy, a minor.
    pub fn new(app: &'static str, serve: impl FnOnce(&Books) -> S) -> Home<S> {
        let household = Books::new(Box::new(Sqlite::in_memory())).unwrap();
        let mut home = Home {
            service: Arc::new(serve(&household)),
            household,
            changes: 0,
            app,
            samples: Samples::new(),
        };
        for person in ["ana", "bo", "cy"] {
            home.change(Change::AddPerson {
                person: person.parse().unwrap(),
                minor: person == "cy",
                owner: person == "ana",
            });
        }
        home.change(Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "ana".parse().unwrap(),
        });
        for (name, display) in [("ana", "安娜"), ("helper", "小幫手")] {
            home.change(Change::SetDisplay {
                name: name.parse().unwrap(),
                display: Some(display.parse().unwrap()),
            });
        }
        home
    }

    pub fn change(&mut self, change: Change) {
        let setup = caller(vec![("service", text("setup")), ("role", text("service"))]);
        let after = self.changes;
        self.household
            .write(&setup, WriteArgs { after, change })
            .unwrap();
        self.changes += 1;
    }

    pub fn keep(&mut self, name: String, bytes: Vec<u8>) {
        let before = self.samples.insert(name.clone(), bytes);
        assert!(before.is_none(), "two samples are {name}");
    }

    /// Asks as `name` and keeps both sides. `case` tells apart the samples
    /// of one method; the plain one has none.
    pub async fn ask<T: DeserializeOwned>(
        &mut self,
        name: &str,
        method: &str,
        case: &str,
        args: &impl Serialize,
    ) -> T {
        let args = to_value(args).unwrap();
        let short = self.short(method).to_owned();
        self.keep(format!("{short}.args{case}.cbor"), cbor(&args));
        let asked = self.service.clone().call(who(name), method.into(), args);
        let reply = asked.await.unwrap();
        self.keep(format!("{short}.reply{case}.cbor"), cbor(&reply));
        from_value(reply).unwrap()
    }

    /// As [`Home::ask`], and nothing is kept.
    pub async fn quietly<T: DeserializeOwned>(
        &mut self,
        name: &str,
        method: &str,
        args: &impl Serialize,
    ) -> T {
        let args = to_value(args).unwrap();
        let asked = self.service.clone().call(who(name), method.into(), args);
        from_value(asked.await.unwrap()).unwrap()
    }

    /// Opens a stream as `name` and keeps what it was asked with.
    pub async fn open(
        &mut self,
        name: &str,
        method: &str,
        case: &str,
        args: &impl Serialize,
    ) -> DuplexStream {
        let args = to_value(args).unwrap();
        let short = self.short(method).to_owned();
        self.keep(format!("{short}.args{case}.cbor"), cbor(&args));
        let opened = self.service.clone();
        let opened = opened.accept_open(who(name), method.into(), args).await;
        let Ok(run) = opened else {
            panic!("not opened: {:?}", opened.err())
        };
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (recv, send) = tokio::io::split(theirs);
        tokio::spawn(run(Duplex {
            send: Box::new(send),
            recv: Box::new(recv),
        }));
        ours
    }

    fn short<'a>(&self, method: &'a str) -> &'a str {
        let short = method.strip_prefix(self.app);
        short.and_then(|s| s.strip_prefix('.')).unwrap()
    }

    fn directory(&self) -> PathBuf {
        let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples");
        samples.join(self.app)
    }

    /// Every one of `methods` has a sample, with the file that `answered`
    /// says its answer is in, and all of them are what is kept.
    pub fn settle(
        &self,
        methods: impl IntoIterator<Item = &'static str>,
        answered: impl Fn(&str) -> &'static str,
    ) {
        let samples = &self.samples;
        for method in methods {
            for file in ["args.cbor", answered(method)] {
                let name = format!("{}.{file}", self.short(method));
                assert!(samples.contains_key(&name), "no {name}");
            }
        }
        let directory = self.directory();
        if std::env::var_os("KURI_DOT_BLESS").is_some() {
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).unwrap();
            for (name, bytes) in samples {
                std::fs::write(directory.join(name), bytes).unwrap();
            }
        }
        let files = std::fs::read_dir(&directory).into_iter().flatten();
        let kept: Samples = files
            .map(|file| {
                let file = file.unwrap();
                let name = file.file_name().into_string().unwrap();
                (name, std::fs::read(file.path()).unwrap())
            })
            .collect();
        let names: BTreeSet<&String> = kept.keys().chain(samples.keys()).collect();
        let stale = |name: &&&String| kept.get(**name) != samples.get(**name);
        let stale: Vec<_> = names.iter().filter(stale).collect();
        let app = self.app;
        assert!(
            stale.is_empty(),
            "not what {app} says now: {stale:?}. If it is meant to change, see samples/mod.rs"
        );
    }
}

/// What came on a stream so far.
pub struct Heard {
    pub stream: DuplexStream,
    pub bytes: Vec<u8>,
}

impl Heard {
    pub fn new(stream: DuplexStream) -> Heard {
        let bytes = Vec::new();
        Heard { stream, bytes }
    }

    /// The next event, and its bytes.
    pub async fn next<E: DeserializeOwned>(&mut self) -> (E, Vec<u8>) {
        let mut length = [0; 4];
        self.stream.read_exact(&mut length).await.unwrap();
        let mut event = vec![0; u32::from_be_bytes(length) as usize];
        self.stream.read_exact(&mut event).await.unwrap();
        self.bytes.extend(length);
        self.bytes.extend(&event);
        (ciborium::from_reader(&event[..]).unwrap(), event)
    }
}

/// The entry of a map, to change.
pub fn entry<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    let Value::Map(entries) = value else {
        panic!("not a map: {value:?}")
    };
    let found = entries.iter_mut().find(|(k, _)| k.as_text() == Some(key));
    &mut found.unwrap_or_else(|| panic!("no {key}")).1
}
