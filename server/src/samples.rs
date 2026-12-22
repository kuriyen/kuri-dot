//! Writes `samples/chat/`: what chat is asked and what it answers, byte for
//! byte, for clients that read and write the contract in another language.
//!
//! Every sample is of a chat that ran: it was asked this, and answered that.
//! The clock and the ids are the test's own, so the bytes are the same each
//! time, and the test fails when they are no longer what is kept. After a
//! deliberate change to the contract, write them again:
//!
//! `KURI_DOT_BLESS=1 cargo test -p kuri-dot --lib samples`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use kuri_dot_chat::api::{self, Cursor, Event};
use kuri_dot_chat::blocks::{Bytes, Picture};
use kuri_dot_chat::fault::CODES;
use kuri_dot_chat::{Block, ConversationId, Dot, Fault, MessageId};
use kuri_link::{AppError, Caller, Duplex, NodeKey, Origin, Service, Value, from_value, to_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

use crate::chat::*;
use crate::files::Folder;
use crate::household::Change;
use crate::logs::Logs;
use crate::service::{Dot as Books, WriteArgs};
use crate::store::Sqlite;

/// 2026-01-01, in Unix milliseconds. The clock moves a second each time it
/// is looked at.
const START: u64 = 1_767_225_600_000;

/// The samples, by the names of their files.
type Samples = BTreeMap<String, Vec<u8>>;

fn cbor(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    ciborium::into_writer(value, &mut bytes).unwrap();
    bytes
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn dot(name: &str) -> Dot {
    name.parse().unwrap()
}

fn id(id: &str) -> MessageId {
    id.parse().unwrap()
}

fn words(text: &str) -> Block {
    Block::Text { text: text.into() }
}

fn caller(claims: Vec<(&str, Value)>) -> Caller {
    Caller {
        origin: Origin::Peer(NodeKey::from_bytes(&[7; 32]).public()),
        claims: Value::Map(claims.into_iter().map(|(k, v)| (text(k), v)).collect()),
    }
}

/// `name` as the gateway says who they are: setup, ana's agent, or a person
/// at the app.
fn who(name: &str) -> Caller {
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

struct Home {
    household: Books,
    changes: u64,
    chat: Arc<ChatService>,
    samples: Samples,
    /// Where the files are, until this is dropped.
    _files: tempfile::TempDir,
}

impl Home {
    /// ana, an owner, with her agent helper; bo; and cy, a minor.
    fn new() -> Home {
        let household = Books::new(Box::new(Sqlite::in_memory())).unwrap();
        let clock = AtomicU64::new(START);
        let clock = move || clock.fetch_add(1000, Ordering::Relaxed);
        let logs = Arc::new(Logs::in_memory());
        let dir = tempfile::tempdir().unwrap();
        let files = Folder::open(dir.path()).unwrap();
        let chat = ChatService::with_clock(logs, files, household.residents(), clock);
        let mut home = Home {
            household,
            changes: 0,
            chat: Arc::new(chat),
            samples: Samples::new(),
            _files: dir,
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

    fn change(&mut self, change: Change) {
        let setup = caller(vec![("service", text("setup")), ("role", text("service"))]);
        let after = self.changes;
        self.household
            .write(&setup, WriteArgs { after, change })
            .unwrap();
        self.changes += 1;
    }

    fn keep(&mut self, name: String, bytes: Vec<u8>) {
        let before = self.samples.insert(name.clone(), bytes);
        assert!(before.is_none(), "two samples are {name}");
    }

    /// Asks as `name` and keeps both sides. `case` tells apart the samples
    /// of one method; the plain one has none.
    async fn ask<T: DeserializeOwned>(
        &mut self,
        name: &str,
        method: &str,
        case: &str,
        args: &impl Serialize,
    ) -> T {
        let args = to_value(args).unwrap();
        let short = method.strip_prefix("chat.").unwrap();
        self.keep(format!("{short}.args{case}.cbor"), cbor(&args));
        let asked = self.chat.clone().call(who(name), method.into(), args);
        let reply = asked.await.unwrap();
        self.keep(format!("{short}.reply{case}.cbor"), cbor(&reply));
        from_value(reply).unwrap()
    }

    /// As [`Home::ask`], and nothing is kept.
    async fn quietly<T: DeserializeOwned>(
        &mut self,
        name: &str,
        method: &str,
        args: &impl Serialize,
    ) -> T {
        let args = to_value(args).unwrap();
        let asked = self.chat.clone().call(who(name), method.into(), args);
        from_value(asked.await.unwrap()).unwrap()
    }

    async fn follow(&mut self, name: &str, case: &str, after: Option<Cursor>) -> Heard {
        let stream = self.open(name, FOLLOW, case, &api::Follow { after }).await;
        Heard {
            stream,
            bytes: Vec::new(),
        }
    }

    /// Opens a stream as `name` and keeps what it was asked with.
    async fn open(
        &mut self,
        name: &str,
        method: &str,
        case: &str,
        args: &impl Serialize,
    ) -> DuplexStream {
        let args = to_value(args).unwrap();
        let short = method.strip_prefix("chat.").unwrap();
        self.keep(format!("{short}.args{case}.cbor"), cbor(&args));
        let opened = self.chat.clone();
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
}

/// What came on a stream so far.
struct Heard {
    stream: DuplexStream,
    bytes: Vec<u8>,
}

impl Heard {
    /// The next event, and its bytes.
    async fn next(&mut self) -> (Event, Vec<u8>) {
        let mut length = [0; 4];
        self.stream.read_exact(&mut length).await.unwrap();
        let mut event = vec![0; u32::from_be_bytes(length) as usize];
        self.stream.read_exact(&mut event).await.unwrap();
        self.bytes.extend(length);
        self.bytes.extend(&event);
        (ciborium::from_reader(&event[..]).unwrap(), event)
    }
}

/// An event's name on the wire. A new kind stops this from compiling until
/// it has a sample.
fn kind(event: &Event) -> &'static str {
    match event {
        Event::Ready { .. } => "ready",
        Event::Conversation { .. } => "conversation",
        Event::Left { .. } => "left",
        Event::Heartbeat {} => "heartbeat",
        Event::End { .. } => "end",
    }
}
const KINDS: [&str; 5] = ["ready", "conversation", "left", "heartbeat", "end"];

fn say(conversation: &ConversationId, message: &str, blocks: Vec<Block>) -> api::Say {
    api::Say {
        conversation: conversation.clone(),
        id: id(message),
        blocks,
        reply_to: None,
    }
}

fn page(conversation: &ConversationId) -> api::Messages {
    api::Messages {
        conversation: conversation.clone(),
        thread: None,
        before: None,
        after: None,
        limit: None,
    }
}

async fn calls(home: &mut Home) -> (ConversationId, ConversationId) {
    let nothing = Value::Map(vec![]);
    let _: People = home.ask("ana", PEOPLE, "", &nothing).await;
    let _: People = home.ask("helper", PEOPLE, ".agent", &nothing).await;

    let with = api::Direct { with: dot("bo") };
    let direct: api::ConversationView = home.ask("ana", DIRECT, "", &with).await;
    let make = api::Group {
        id: id("g1"),
        name: "週末爬山".into(),
        description: "星期六早上出發".into(),
        members: vec![dot("bo")],
    };
    let group: api::ConversationView = home.ask("ana", GROUP, "", &make).await;
    let add = api::Add {
        conversation: group.id.clone(),
        id: id("g2"),
        members: vec![dot("helper")],
    };
    let group: api::ConversationView = home.ask("ana", ADD, "", &add).await;

    // Every kind of block.
    let every = vec![
        Block::Mention { dot: dot("helper") },
        words(" 星期六會下雨嗎？"),
        Block::MentionAll {},
        Block::Link {
            url: "https://example.org/map".into(),
            text: Some("路線".into()),
        },
        Block::Link {
            url: "https://example.org/weather".into(),
            text: None,
        },
        Block::Code {
            language: Some("sh".into()),
            text: "date -d saturday".into(),
        },
        Block::Code {
            language: None,
            text: "Sat".into(),
        },
    ];
    let _: api::MessageView = home.ask("ana", SAY, "", &say(&group.id, "m1", every)).await;
    let answer = api::Say {
        reply_to: Some(id("m1")),
        ..say(&group.id, "m2", vec![words("會，帶傘。")])
    };
    let _: api::MessageView = home.ask("helper", SAY, ".answer", &answer).await;
    let wrong = say(&group.id, "m3", vec![words("早上七點")]);
    let _: api::MessageView = home.quietly("bo", SAY, &wrong).await;
    let edit = api::Edit {
        conversation: group.id.clone(),
        id: id("e1"),
        message: id("m3"),
        blocks: vec![words("早上八點")],
    };
    let _: api::MessageView = home.ask("bo", EDIT, "", &edit).await;
    let oops = say(&group.id, "m4", vec![words("發錯了")]);
    let _: api::MessageView = home.quietly("bo", SAY, &oops).await;
    let recall = api::Recall {
        conversation: group.id.clone(),
        id: id("r1"),
        message: id("m4"),
    };
    let _: api::MessageView = home.ask("bo", RECALL, "", &recall).await;
    let react = |request: &str, emoji: &str, on| api::React {
        conversation: group.id.clone(),
        id: id(request),
        message: id("m2"),
        emoji: emoji.into(),
        on,
    };
    let _: api::MessageView = home.quietly("bo", REACT, &react("x1", "👍", true)).await;
    let _: api::MessageView = home.ask("ana", REACT, "", &react("x2", "👍", true)).await;
    let _: api::MessageView = home.quietly("ana", REACT, &react("x3", "🌧️", true)).await;
    let _: api::MessageView = home
        .ask("ana", REACT, ".off", &react("x4", "🌧️", false))
        .await;

    // Everything at once: answered, edited, recalled, reacted to.
    let _: api::MessagePage = home.ask("ana", MESSAGES, "", &page(&group.id)).await;
    let newest = api::Messages {
        limit: Some(1),
        ..page(&group.id)
    };
    let newest: api::MessagePage = home.ask("ana", MESSAGES, ".newest", &newest).await;
    let before = api::Messages {
        before: newest.before,
        limit: Some(2),
        ..page(&group.id)
    };
    let _: api::MessagePage = home.ask("ana", MESSAGES, ".before", &before).await;
    let none = api::Messages {
        after: newest.after,
        ..page(&group.id)
    };
    let _: api::MessagePage = home.ask("ana", MESSAGES, ".after", &none).await;
    let thread = api::Messages {
        thread: Some(id("m1")),
        ..page(&group.id)
    };
    let _: api::MessagePage = home.ask("ana", MESSAGES, ".thread", &thread).await;

    let one = api::Get {
        conversation: group.id.clone(),
    };
    let _: api::ConversationView = home.ask("ana", GET, "", &one).await;
    let read = api::Read {
        conversation: group.id.clone(),
        message: id("m2"),
    };
    let _: api::ConversationView = home.ask("ana", READ, "", &read).await;
    let first = api::List {
        after: None,
        limit: Some(1),
    };
    let first: api::Conversations = home.ask("ana", LIST, "", &first).await;
    let rest = api::List {
        after: first.next,
        limit: None,
    };
    let _: api::Conversations = home.ask("ana", LIST, ".after", &rest).await;
    let since = api::Changes {
        conversation: group.id.clone(),
        after: group.place,
        limit: Some(2),
    };
    let more: api::Changed = home.ask("ana", CHANGES, "", &since).await;
    assert!(more.more);
    let since = api::Changes {
        after: more.after,
        limit: None,
        ..since
    };
    let rest: api::Changed = home.ask("ana", CHANGES, ".rest", &since).await;
    assert!(!rest.more);
    (direct.id, group.id)
}

/// ana sends a picture and a preview of it, and says it; bo fetches it, and
/// fetches the end of it once more.
async fn files(home: &mut Home, group: &ConversationId) {
    let mut kept = Vec::new();
    for (case, bytes) in [("", "the picture"), (".preview", "a preview")] {
        let ask = api::Upload {
            conversation: group.clone(),
            size: bytes.len() as u64,
        };
        let mut stream = home.open("ana", UPLOAD, case, &ask).await;
        stream.write_all(bytes.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        match ciborium::from_reader(&answer[..]).unwrap() {
            api::Uploaded::Kept { file, size } => kept.push(Bytes { file, size }),
            refused => panic!("{refused:?}"),
        }
        home.keep(format!("upload.sent{case}.bin"), bytes.into());
        home.keep(format!("upload.reply{case}.cbor"), answer);
    }
    let short = api::Upload {
        conversation: group.clone(),
        size: 9,
    };
    let mut stream = home.open("ana", UPLOAD, ".short", &short).await;
    stream.write_all(b"cut").await.unwrap();
    stream.shutdown().await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    home.keep("upload.reply.short.cbor".into(), answer);

    let [picture, preview] = &kept[..] else {
        unreachable!("two were sent")
    };
    let blocks = vec![
        words("山頂"),
        Block::File {
            file: picture.file.clone(),
            size: picture.size,
            name: "山頂.jpg".into(),
            media: "image/jpeg".into(),
            picture: Some(Picture {
                width: 4000,
                height: 3000,
                preview: Some(preview.clone()),
            }),
        },
        Block::File {
            file: preview.file.clone(),
            size: preview.size,
            name: "路線.pdf".into(),
            media: "application/pdf".into(),
            picture: None,
        },
    ];
    let said = say(group, "m6", blocks);
    let _: api::MessageView = home.ask("ana", SAY, ".files", &said).await;
    for (case, offset) in [("", 0), (".rest", 4)] {
        let ask = api::Download {
            conversation: group.clone(),
            message: id("m6"),
            file: picture.file.clone(),
            offset,
        };
        let mut stream = home.open("bo", DOWNLOAD, case, &ask).await;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        home.keep(format!("download.stream{case}.bin"), bytes);
    }
}

/// bo follows: is told of what is said, hears nothing for a while, is taken
/// out of the group, and then out of the household.
async fn stream(home: &mut Home, direct: &ConversationId, group: &ConversationId) {
    let mut heard = home.follow("bo", "", None).await;
    let (ready, _) = heard.next().await;
    let Event::Ready { cursor } = ready else {
        panic!("not ready first: {ready:?}")
    };
    drop(heard);

    let mut heard = home.follow("bo", ".after", Some(cursor)).await;
    let mut told = vec![heard.next().await];
    let hello = say(direct, "m5", vec![words("你也來嗎？")]);
    let _: api::MessageView = home.quietly("ana", SAY, &hello).await;
    told.push(heard.next().await);
    told.push(heard.next().await);
    let others = api::Remove {
        conversation: group.clone(),
        id: id("g3"),
        members: vec![dot("bo")],
    };
    let _: api::Removed = home.ask("ana", REMOVE, "", &others).await;
    told.push(heard.next().await);
    home.change(Change::RemovePerson {
        person: "bo".parse().unwrap(),
    });
    told.push(heard.next().await);
    let kinds: Vec<&str> = told.iter().map(|(event, _)| kind(event)).collect();
    assert_eq!(kinds, ["ready", "conversation", "heartbeat", "left", "end"]);
    for (event, bytes) in told {
        home.keep(format!("follow.event.{}.cbor", kind(&event)), bytes);
    }
    let nothing_more = heard.stream.read(&mut [0]).await.unwrap();
    assert_eq!(nothing_more, 0);
    home.keep("follow.stream.bin".into(), heard.bytes);

    let leave = api::Remove {
        conversation: group.clone(),
        id: id("g4"),
        members: vec![dot("helper")],
    };
    let _: api::Removed = home.ask("helper", REMOVE, ".left", &leave).await;
}

/// The entry of a map, to change.
fn entry<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    let Value::Map(entries) = value else {
        panic!("not a map: {value:?}")
    };
    let found = entries.iter_mut().find(|(k, _)| k.as_text() == Some(key));
    &mut found.unwrap_or_else(|| panic!("no {key}")).1
}

/// Answers of a kuri-dot newer than this one, with what the contract may
/// grow by: a client that knows only this one reads them all the same.
fn later(home: &mut Home) {
    let new = |name: &str| (text(name), Value::Map(vec![(text("a"), 1.into())]));
    let mut page: Value = ciborium::from_reader(&home.samples["messages.reply.cbor"][..]).unwrap();
    page.as_map_mut().unwrap().push(new("later"));
    let messages = entry(&mut page, "messages").as_array_mut().unwrap();
    messages[0].as_map_mut().unwrap().push(new("later"));
    let blocks = entry(&mut messages[0], "blocks").as_array_mut().unwrap();
    blocks.push(Value::Map(vec![
        (text("type"), text("later")),
        (text("what"), text("a block nobody knows yet")),
    ]));
    home.keep("later.messages.reply.cbor".into(), cbor(&page));

    let event = Value::Map(vec![
        (text("event"), text("later")),
        (text("cursor"), text("9")),
    ]);
    home.keep("later.follow.event.cbor".into(), cbor(&event));
    let fault = text("later: a refusal nobody knows yet");
    home.keep("later.fault.cbor".into(), cbor(&fault));
}

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../samples/chat")
}

fn kept() -> Samples {
    let files = std::fs::read_dir(directory()).into_iter().flatten();
    files
        .map(|file| {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            (name, std::fs::read(file.path()).unwrap())
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn samples_are_what_chat_says() {
    let mut home = Home::new();
    let (direct, group) = calls(&mut home).await;
    tokio::time::timeout(Duration::from_secs(600), async {
        files(&mut home, &group).await;
        stream(&mut home, &direct, &group).await;
    })
    .await
    .expect("the streams say all of it");
    let faults = CODES.map(|code| text(&Fault::new(code, "what is said to people").to_string()));
    home.keep("faults.cbor".into(), cbor(&Value::Array(faults.to_vec())));
    later(&mut home);
    // bo was removed while the stream was heard.
    let forget = Forget {
        person: "bo".parse().unwrap(),
        number: home.changes,
    };
    let _: BTreeMap<String, u8> = home.ask("setup", FORGET, "", &forget).await;

    let samples = home.samples;
    for method in METHODS.into_iter().chain([FORGET]) {
        let short = method.strip_prefix("chat.").unwrap();
        assert!(
            samples.contains_key(&format!("{short}.args.cbor")),
            "{method}"
        );
        let reply = match method {
            FOLLOW | DOWNLOAD => format!("{short}.stream.bin"),
            _ => format!("{short}.reply.cbor"),
        };
        assert!(samples.contains_key(&reply), "{method}");
    }
    for kind in KINDS {
        assert!(samples.contains_key(&format!("follow.event.{kind}.cbor")));
    }

    if std::env::var_os("KURI_DOT_BLESS").is_some() {
        let _ = std::fs::remove_dir_all(directory());
        std::fs::create_dir_all(directory()).unwrap();
        for (name, bytes) in &samples {
            std::fs::write(directory().join(name), bytes).unwrap();
        }
    }
    let kept = kept();
    let names: BTreeSet<&String> = kept.keys().chain(samples.keys()).collect();
    let stale = |name: &&&String| kept.get(**name) != samples.get(**name);
    let stale: Vec<_> = names.iter().filter(stale).collect();
    assert!(
        stale.is_empty(),
        "not what chat says now: {stale:?}. If it is meant to change, see the top of this file"
    );
}

/// What a client sends is refused, and not read in part, when this kuri-dot
/// does not know all of it: the other half of how the contract may grow.
#[tokio::test]
async fn what_is_asked_is_read_whole_or_not_at_all() {
    let home = Home::new();
    let ask = |method: &str, args: Vec<(Value, Value)>| {
        let chat = home.chat.clone();
        chat.call(who("ana"), method.into(), Value::Map(args))
    };
    let refused = ask(
        DIRECT,
        vec![(text("with"), text("bo")), (text("later"), 1.into())],
    );
    assert!(matches!(refused.await, Err(AppError::BadArgs(_))));
    let refused = ask("chat.later", vec![]).await;
    assert!(matches!(refused, Err(AppError::NoSuchMethod(_))));
}
