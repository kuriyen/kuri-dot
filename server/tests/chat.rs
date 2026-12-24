//! The `kuri-dot` program behind a real gateway: setup writes the household,
//! two people's devices talk through it, and all of it is there after a
//! restart. A preview page reads none of it.

mod common;

use std::time::Duration;

use common::{MINUTE, Running, loopback, start};
use kuri_dot::calendar;
use kuri_dot::chat::{APP, DIRECT, DOWNLOAD, FOLLOW, MESSAGES, SAY, UPLOAD};
use kuri_dot::household::Change;
use kuri_dot::note as notes;
use kuri_dot::service::{self, WriteArgs};
use kuri_dot_calendar::api::{CalendarView, Calendars, List, Make};
use kuri_dot_chat::api::{
    ConversationView, Cursor, Direct, Download, Event, Follow, MessagePage, MessageView, Messages,
    Say, Upload, Uploaded,
};
use kuri_dot_chat::{Block, Code, Fault};
use kuri_dot_note::{What, api as note};
use kuri_link::{
    CallError, Duplex, Gateway, Given, Household, Node, PairedAs, Pairing, PeerAddr, PeerSet,
    Person, Relays, Role, Scope, from_value, to_value,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn node() -> Node {
    Node::builder()
        .relays(Relays::None)
        .bind_addr(loopback())
        .bind()
        .await
        .unwrap()
}

/// `asker`'s answer from `app`, asked again until kuri-dot is there to give
/// one: it takes a moment to start, and to be known to the gateway.
async fn ask<A: serde::Serialize, T: serde::de::DeserializeOwned>(
    asker: &Node,
    at: &PeerAddr,
    app: &str,
    method: &str,
    args: &A,
    program: &mut Running,
) -> Result<T, Fault> {
    loop {
        if let Ok(conn) = asker.connect(at.clone(), app).await {
            match conn.call(method, to_value(args).unwrap()).await {
                Ok(value) => return Ok(from_value(value).unwrap()),
                Err(CallError::Fault(fault)) => {
                    if let Some(fault) = Fault::parse(&fault.message) {
                        return Err(fault);
                    }
                }
                Err(_) => {}
            }
        }
        assert!(
            program.0.try_wait().unwrap().is_none(),
            "kuri-dot stopped by itself"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `asker` follows from `after`.
async fn follow(
    asker: &Node,
    at: &PeerAddr,
    after: Option<Cursor>,
    program: &mut Running,
) -> Result<Duplex, Fault> {
    open(asker, at, FOLLOW, &Follow { after }, program).await
}

/// A stream `asker` opens, asked again until kuri-dot is there.
async fn open(
    asker: &Node,
    at: &PeerAddr,
    method: &str,
    args: &impl serde::Serialize,
    program: &mut Running,
) -> Result<Duplex, Fault> {
    let args = to_value(args).unwrap();
    loop {
        if let Ok(conn) = asker.connect(at.clone(), APP).await {
            match conn.open(method, args.clone()).await {
                Ok(stream) => return Ok(stream),
                Err(CallError::Fault(fault)) => {
                    if let Some(fault) = Fault::parse(&fault.message) {
                        return Err(fault);
                    }
                }
                Err(_) => {}
            }
        }
        assert!(
            program.0.try_wait().unwrap().is_none(),
            "kuri-dot stopped by itself"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The next event but a heartbeat; none once the stream is over or cut.
async fn next(stream: &mut Duplex) -> Option<Event> {
    loop {
        let mut length = [0; 4];
        stream.recv.read_exact(&mut length).await.ok()?;
        let mut frame = vec![0; u32::from_be_bytes(length) as usize];
        stream.recv.read_exact(&mut frame).await.ok()?;
        match ciborium::from_reader(&frame[..]).unwrap() {
            Event::Heartbeat {} => {}
            event => return Some(event),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_talk_and_it_is_kept() {
    tokio::time::timeout(MINUTE, async {
        let household = Household::new();
        household
            .set(Given::from_words(2, ["ana=owner", "bo=minor"]).unwrap())
            .unwrap();
        let phones = Pairing::new(PeerSet::default().with_household(household));
        let gateway = Gateway::new(PeerSet::default());
        let gateway_node = Node::builder()
            .relays(Relays::None)
            .bind_addr(loopback())
            .pairing(phones.clone())
            .gateway(gateway.clone())
            .bind()
            .await
            .unwrap();
        let at = gateway_node.bound_addr();
        let pair = async |paired: PairedAs| {
            let device = node().await;
            let ticket = phones.issue_as(at.clone(), MINUTE, Scope::all(), paired);
            device.pair(&ticket).await.unwrap();
            device
        };
        let person = |name: &str| Some(Person::new(name).unwrap());
        let setup = pair(PairedAs::Service(Person::new("setup").unwrap())).await;
        let ana = pair(PairedAs::device(Role::App, person("ana"))).await;
        let bo = pair(PairedAs::device(Role::Page, person("bo"))).await;
        let preview = pair(PairedAs::device(Role::Preview, person("ana"))).await;
        let helper = pair(PairedAs::Agent {
            name: Person::new("helper").unwrap(),
            acts_for: Person::new("ana").unwrap(),
        })
        .await;

        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("gateway.ticket"),
            gateway.pairing().issue(at.clone(), MINUTE).to_string(),
        )
        .unwrap();
        let mut program = start(&state);
        let person = |name: &str| Change::AddPerson {
            person: name.parse().unwrap(),
            minor: name == "bo",
            owner: name == "ana",
        };
        let agent = Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "ana".parse().unwrap(),
        };
        let changes = [person("ana"), person("bo"), agent];
        for (after, change) in changes.into_iter().enumerate() {
            let after = after as u64;
            let write = WriteArgs { after, change };
            let _: service::Written = ask(
                &setup,
                &at,
                service::APP,
                service::WRITE,
                &write,
                &mut program,
            )
            .await
            .unwrap();
        }

        let with = Direct {
            with: "bo".parse().unwrap(),
        };
        let direct: ConversationView = ask(&ana, &at, APP, DIRECT, &with, &mut program)
            .await
            .unwrap();
        let say = Say {
            conversation: direct.id.clone(),
            id: "m1".parse().unwrap(),
            blocks: vec![Block::Text {
                text: "飯好了".into(),
            }],
            reply_to: None,
        };
        let mut hearing = follow(&bo, &at, None, &mut program).await.unwrap();
        let ready = next(&mut hearing).await;
        assert!(matches!(ready, Some(Event::Ready { .. })), "{ready:?}");
        let refused = follow(&preview, &at, None, &mut program).await;
        assert_eq!(refused.unwrap_err().code, Code::NotMember);

        let said: MessageView = ask(&ana, &at, APP, SAY, &say, &mut program).await.unwrap();
        let Some(Event::Conversation {
            conversation,
            cursor,
        }) = next(&mut hearing).await
        else {
            panic!("bo does not hear of it");
        };
        assert_eq!(conversation.last.as_ref(), Some(&said));
        assert_eq!(conversation.unread, 1);

        let messages = Messages {
            conversation: direct.id,
            thread: None,
            before: None,
            after: None,
            limit: None,
        };
        let heard: MessagePage = ask(&bo, &at, APP, MESSAGES, &messages, &mut program)
            .await
            .unwrap();
        assert_eq!(heard.messages, [said]);
        let refused: Result<MessagePage, Fault> =
            ask(&preview, &at, APP, MESSAGES, &messages, &mut program).await;
        assert_eq!(refused.unwrap_err().code, Code::NotMember);

        // The same program has their calendars, beside chat.
        let make = Make {
            id: "c".parse().unwrap(),
            name: "課".into(),
        };
        let made: CalendarView = ask(&bo, &at, calendar::APP, calendar::MAKE, &make, &mut program)
            .await
            .unwrap();
        // With whom it is shared is not in a list.
        let made = CalendarView {
            shared: None,
            ..made
        };

        // And their notes.
        let groceries = note::Make {
            id: "n".parse().unwrap(),
            title: "買菜".into(),
            what: What::Text {
                text: "牛奶".into(),
            },
        };
        let noted: note::Changed = ask(&bo, &at, notes::APP, notes::MAKE, &groceries, &mut program)
            .await
            .unwrap();
        let noted = noted.note.unwrap();

        while !state.join("gateway").exists() || state.join("gateway.ticket").exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        drop(program);
        let mut program = start(&state);
        let kept: MessagePage = ask(&bo, &at, APP, MESSAGES, &messages, &mut program)
            .await
            .unwrap();
        assert_eq!(kept, heard);
        let calendars: Calendars = ask(
            &bo,
            &at,
            calendar::APP,
            calendar::LIST,
            &List::default(),
            &mut program,
        )
        .await
        .unwrap();
        assert_eq!(calendars.calendars[1..], [made]);
        let get = note::Get {
            note: noted.id.clone(),
        };
        let kept: note::NoteView = ask(&bo, &at, notes::APP, notes::GET, &get, &mut program)
            .await
            .unwrap();
        assert_eq!(kept, noted);

        // The stream went with the program, and goes on where it was.
        assert_eq!(next(&mut hearing).await, None);
        let more = Say {
            id: "m2".parse().unwrap(),
            ..say
        };
        let more: MessageView = ask(&ana, &at, APP, SAY, &more, &mut program).await.unwrap();
        let mut hearing = follow(&bo, &at, Some(cursor), &mut program).await.unwrap();
        next(&mut hearing).await;
        let Some(Event::Conversation { conversation, .. }) = next(&mut hearing).await else {
            panic!("bo does not hear of it");
        };
        assert_eq!(conversation.last, Some(more));

        // ana's agent hears her and answers, as itself.
        let mut hearing = follow(&helper, &at, None, &mut program).await.unwrap();
        next(&mut hearing).await;
        let with = Direct {
            with: "helper".parse().unwrap(),
        };
        let asked: ConversationView = ask(&ana, &at, APP, DIRECT, &with, &mut program)
            .await
            .unwrap();
        let say = |id: &str, words: &str, reply_to: Option<&str>| Say {
            conversation: asked.id.clone(),
            id: id.parse().unwrap(),
            blocks: vec![Block::Text { text: words.into() }],
            reply_to: reply_to.map(|m| m.parse().unwrap()),
        };
        let question = say("q", "明天下雨嗎", None);
        let question: MessageView = ask(&ana, &at, APP, SAY, &question, &mut program)
            .await
            .unwrap();
        let heard = loop {
            match next(&mut hearing).await {
                Some(Event::Conversation { conversation, .. }) => {
                    if let Some(last) = conversation.last {
                        break last;
                    }
                }
                other => panic!("the agent does not hear of it: {other:?}"),
            }
        };
        assert_eq!(heard, question);
        let answer = say("a", "會，帶傘", Some("q"));
        let answer: MessageView = ask(&helper, &at, APP, SAY, &answer, &mut program)
            .await
            .unwrap();
        assert_eq!(answer.by.as_str(), "helper");
        let messages = Messages {
            conversation: asked.id.clone(),
            ..messages
        };
        let read: MessagePage = ask(&ana, &at, APP, MESSAGES, &messages, &mut program)
            .await
            .unwrap();
        assert_eq!(read.messages, [question, answer]);

        // She sends it a file, larger than one frame may be, and it reads it.
        let bytes: Vec<u8> = (0..3_000_000_u32).map(|n| (n / 9) as u8).collect();
        let upload = Upload {
            conversation: asked.id.clone(),
            size: bytes.len() as u64,
        };
        let mut sending = open(&ana, &at, UPLOAD, &upload, &mut program)
            .await
            .unwrap();
        sending.send.write_all(&bytes).await.unwrap();
        sending.send.shutdown().await.unwrap();
        let mut kept = Vec::new();
        sending.recv.read_to_end(&mut kept).await.unwrap();
        let Uploaded::Kept { file, size } = ciborium::from_reader(&kept[..]).unwrap() else {
            panic!("the file is not kept")
        };
        let photo = Say {
            blocks: vec![Block::File {
                file: file.clone(),
                size,
                name: "雲.jpg".into(),
                media: "image/jpeg".into(),
                picture: None,
            }],
            ..say("f", "", None)
        };
        let _: MessageView = ask(&ana, &at, APP, SAY, &photo, &mut program)
            .await
            .unwrap();
        let download = Download {
            conversation: asked.id.clone(),
            message: photo.id,
            file,
            offset: 0,
        };
        let mut fetching = open(&helper, &at, DOWNLOAD, &download, &mut program)
            .await
            .unwrap();
        let mut fetched = Vec::new();
        fetching.recv.read_to_end(&mut fetched).await.unwrap();
        assert!(fetched == bytes, "{} bytes came", fetched.len());
        let refused = open(&bo, &at, DOWNLOAD, &download, &mut program).await;
        assert_eq!(refused.unwrap_err().code, Code::NotFound);

        let refused: Result<ConversationView, Fault> =
            ask(&bo, &at, APP, DIRECT, &with, &mut program).await;
        assert_eq!(refused.unwrap_err().code, Code::Unreachable);
    })
    .await
    .expect("within a minute");
}
