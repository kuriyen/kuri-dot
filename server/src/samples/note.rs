//! What notes are asked and what they answer.

use std::sync::Arc;
use std::time::Duration;

use kuri_dot_note::api::{self, Cursor, Told};
use kuri_dot_note::fault::CODES;
use kuri_dot_note::{Fault, Id, New, NoteId, To, What};
use kuri_link::{AppError, Service, Value};
use tokio::io::AsyncReadExt;

use super::{Books, Heard, cbor, clock, dot, text, who};
use crate::follow::Streams;
use crate::household::Change;
use crate::logs::Logs;
use crate::note::*;

type Home = super::Home<NoteService>;

fn home() -> Home {
    Home::new(APP, |household: &Books| {
        let logs = Arc::new(Logs::in_memory());
        NoteService::with_clock(logs, household.residents(), Streams::default(), clock())
    })
}

fn id(id: &str) -> Id {
    id.parse().unwrap()
}

fn new(name: &str, text: &str) -> New {
    New {
        id: id(name),
        text: text.into(),
    }
}

/// An event's name on the wire. A new kind stops this from compiling until
/// it has a sample.
fn kind(told: &Told) -> &'static str {
    match told {
        Told::Ready { .. } => "ready",
        Told::Changed { .. } => "changed",
        Told::Heartbeat {} => "heartbeat",
        Told::End { .. } => "end",
    }
}
const KINDS: [&str; 4] = ["ready", "changed", "heartbeat", "end"];

/// Everything that is called. Returns a list of ana's that nobody else has.
async fn calls(home: &mut Home) -> NoteId {
    let nothing = Value::Map(vec![]);
    let _: People = home.ask("ana", PEOPLE, "", &nothing).await;

    // One of text, and one of things to do.
    let make = api::Make {
        id: id("n1"),
        title: "紅燒肉".into(),
        what: What::Text {
            text: "五花肉一斤\n冰糖少許".into(),
        },
    };
    let made: api::Changed = home.ask("ana", MAKE, "", &make).await;
    let recipe = made.note.unwrap().id;
    let make = api::Make {
        id: id("n2"),
        title: "買菜".into(),
        what: What::List {
            items: vec![new("i1", "牛奶"), new("i2", "雞蛋")],
        },
    };
    let made: api::Changed = home.ask("ana", MAKE, ".list", &make).await;
    let list = made.note.unwrap().id;

    for (case, request, with) in [("", "s1", "bo"), (".agent", "s2", "helper")] {
        let share = api::Share {
            note: list.clone(),
            id: id(request),
            with: dot(with),
        };
        let _: api::Changed = home.ask("ana", SHARE, case, &share).await;
    }
    let title = api::Title {
        note: list.clone(),
        id: id("t1"),
        title: "週末買菜".into(),
    };
    let _: api::Changed = home.ask("bo", TITLE, "", &title).await;
    let write = api::Write {
        note: recipe.clone(),
        id: id("w1"),
        seen: id("n1"),
        text: "五花肉兩斤\n冰糖少許\n慢火一小時".into(),
    };
    let _: api::Changed = home.ask("ana", WRITE, "", &write).await;

    let add = |request: &str, items, to| api::Add {
        note: list.clone(),
        id: id(request),
        items,
        to,
    };
    let last = add("a1", vec![new("i3", "米"), new("i4", "油")], To::Last {});
    let _: api::Changed = home.ask("bo", ADD, "", &last).await;
    let first = add("a2", vec![new("i5", "鹽")], To::First {});
    let _: api::Changed = home.ask("helper", ADD, ".first", &first).await;
    let after = To::After { item: id("i1") };
    let after = add("a3", vec![new("i6", "酸奶")], after);
    let _: api::Changed = home.ask("ana", ADD, ".after", &after).await;
    let reword = api::Reword {
        note: list.clone(),
        id: id("r1"),
        item: id("i1"),
        seen: id("n2"),
        text: "牛奶兩盒".into(),
    };
    let _: api::Changed = home.ask("bo", REWORD, "", &reword).await;
    let tick = |request: &str, items: &[&str], done| api::Tick {
        note: list.clone(),
        id: id(request),
        items: items.iter().map(|item| id(item)).collect(),
        done,
    };
    let done = tick("d1", &["i1", "i2"], true);
    let _: api::Changed = home.ask("bo", TICK, "", &done).await;
    let not = tick("d2", &["i2"], false);
    let _: api::Changed = home.ask("ana", TICK, ".off", &not).await;
    let to_end = api::Move {
        note: list.clone(),
        id: id("m1"),
        item: id("i5"),
        to: To::Last {},
    };
    let _: api::Changed = home.ask("ana", MOVE, "", &to_end).await;

    let _: api::Notes = home.ask("ana", LIST, "", &api::List::default()).await;
    let get = |note: &NoteId| api::Get { note: note.clone() };
    let _: api::NoteView = home.ask("ana", GET, "", &get(&recipe)).await;
    let _: api::NoteView = home.ask("bo", GET, ".list", &get(&list)).await;

    let remove = api::Remove {
        note: list.clone(),
        id: id("x1"),
        items: [id("i1")].into(),
    };
    let _: api::Changed = home.ask("ana", REMOVE, "", &remove).await;
    let unshare = |request: &str, with: &str| api::Unshare {
        note: list.clone(),
        id: id(request),
        with: dot(with),
    };
    let _: api::Changed = home.ask("ana", UNSHARE, "", &unshare("u1", "helper")).await;
    // bo leaves by himself, and has nothing of it any more.
    let _: api::Changed = home
        .ask("bo", UNSHARE, ".leave", &unshare("u2", "bo"))
        .await;
    let delete = api::Delete {
        note: recipe,
        id: id("x2"),
    };
    let _: api::Changed = home.ask("ana", DELETE, "", &delete).await;

    // The next of many.
    let page = api::List {
        after: Some(Cursor(format!("1767226000000/{list}"))),
    };
    let _: api::Notes = home.ask("ana", LIST, ".after", &page).await;
    list
}

async fn follow(home: &mut Home, case: &str, after: Option<Cursor>) -> Heard {
    Heard::new(home.open("bo", FOLLOW, case, &api::Follow { after }).await)
}

/// bo follows: is told that a list is shared with him, hears nothing for a
/// while, and is taken out of the household.
async fn stream(home: &mut Home, list: &NoteId) {
    let mut heard = follow(home, "", None).await;
    let (ready, _) = heard.next::<Told>().await;
    let Told::Ready { cursor } = ready else {
        panic!("not ready first: {ready:?}")
    };
    drop(heard);

    let mut heard = follow(home, ".after", Some(cursor)).await;
    let mut told: Vec<(Told, Vec<u8>)> = vec![heard.next().await];
    let share = api::Share {
        note: list.clone(),
        id: id("s3"),
        with: dot("bo"),
    };
    let _: api::Changed = home.quietly("ana", SHARE, &share).await;
    told.push(heard.next().await);
    told.push(heard.next().await);
    home.change(Change::RemovePerson {
        person: "bo".parse().unwrap(),
    });
    told.push(heard.next().await);
    let kinds: Vec<&str> = told.iter().map(|(event, _)| kind(event)).collect();
    assert_eq!(kinds, ["ready", "changed", "heartbeat", "end"]);
    for (event, bytes) in told {
        home.keep(format!("follow.event.{}.cbor", kind(&event)), bytes);
    }
    assert_eq!(heard.stream.read(&mut [0]).await.unwrap(), 0);
    home.keep("follow.stream.bin".into(), heard.bytes);
}

#[tokio::test(start_paused = true)]
async fn samples_are_what_notes_say() {
    let mut home = home();
    let list = calls(&mut home).await;
    tokio::time::timeout(Duration::from_secs(600), stream(&mut home, &list))
        .await
        .expect("the stream says all of it");
    let faults = CODES.map(|code| text(&Fault::new(code, "what is said to people").to_string()));
    for kind in KINDS {
        assert!(
            home.samples
                .contains_key(&format!("follow.event.{kind}.cbor"))
        );
    }
    // Of a newer kuri-dot: a client that knows only this one passes over both.
    let event = Value::Map(vec![
        (text("event"), text("later")),
        (text("cursor"), text("9")),
    ]);
    home.keep("later.follow.event.cbor".into(), cbor(&event));
    let fault = text("later: a refusal nobody knows yet");
    home.keep("later.fault.cbor".into(), cbor(&fault));
    home.keep("faults.cbor".into(), cbor(&Value::Array(faults.to_vec())));
    home.settle(METHODS, |method| match method {
        FOLLOW => "stream.bin",
        _ => "reply.cbor",
    });
}

/// As chat does: what is not known whole is not read in part.
#[tokio::test]
async fn what_is_asked_is_read_whole_or_not_at_all() {
    let home = home();
    let ask = |method: &str, args: Vec<(Value, Value)>| {
        let notes = home.service.clone();
        notes.call(who("ana"), method.into(), Value::Map(args))
    };
    let refused = ask(LIST, vec![(text("later"), 1.into())]).await;
    assert!(matches!(refused, Err(AppError::BadArgs(_))), "{refused:?}");
    let refused = ask("note.later", vec![]).await;
    assert!(matches!(refused, Err(AppError::NoSuchMethod(_))));
    // A name that breaks its rule is a fault of its own.
    let refused = ask(GET, vec![(text("note"), text(""))]).await;
    let Err(AppError::Failed(message)) = &refused else {
        panic!("{refused:?}")
    };
    assert!(message.starts_with("bad_id: "), "{message}");
}
