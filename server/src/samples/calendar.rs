//! What calendars are asked and what they answer.

use std::sync::Arc;
use std::time::Duration;

use jiff::civil::{Date, date};
use kuri_dot_calendar::api::{self, Cursor, Told};
use kuri_dot_calendar::fault::CODES;
use kuri_dot_calendar::{
    CalendarId, Event, Every, Fault, Id, Level, Repeat, Reply, What, When, With,
};
use kuri_link::{AppError, Service, Value};
use tokio::io::AsyncReadExt;

use super::{Books, Heard, cbor, clock, dot, text, who};
use crate::calendar::*;
use crate::follow::Streams;
use crate::household::Change;
use crate::logs::Logs;

type Home = super::Home<CalendarService>;

const ZONE: &str = "Asia/Shanghai";

fn home() -> Home {
    Home::new(APP, |household: &Books| {
        let logs = Arc::new(Logs::in_memory());
        CalendarService::with_clock(logs, household.residents(), Streams::default(), clock())
    })
}

fn id(id: &str) -> Id {
    id.parse().unwrap()
}

/// A day of January 2026.
fn day(day: i8) -> Date {
    date(2026, 1, day)
}

fn timed(title: &str, on: i8, from: i8, to: i8) -> What {
    What {
        title: title.into(),
        when: When::Timed {
            start: day(on).at(from, 0, 0, 0),
            end: day(on).at(to, 0, 0, 0),
            zone: ZONE.into(),
        },
        place: String::new(),
        notes: String::new(),
        private: false,
        free: false,
        remind: vec![],
    }
}

fn once(what: What) -> Event {
    Event {
        what,
        repeat: None,
        guests: vec![],
    }
}

fn week() -> api::Between {
    api::Between {
        first: day(5),
        last: day(11),
        zone: ZONE.into(),
        calendars: None,
        from: 0,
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

/// Everything that is called. Returns ana's own calendar.
async fn calls(home: &mut Home) -> CalendarId {
    let nothing = Value::Map(vec![]);
    let _: People = home.ask("ana", PEOPLE, "", &nothing).await;

    // Her own is there from the start; one more is made, and shared.
    let make = api::Make {
        id: id("c1"),
        name: "孩子的課".into(),
    };
    let made: api::CalendarView = home.ask("ana", MAKE, "", &make).await;
    let name = api::Name {
        calendar: made.id.clone(),
        id: id("c2"),
        name: "課外班".into(),
    };
    let _: api::CalendarView = home.ask("ana", NAME, "", &name).await;
    let share = |request: &str, with, level| api::Share {
        calendar: made.id.clone(),
        id: id(request),
        with,
        level,
    };
    let bo = With::Dot { dot: dot("bo") };
    let to_bo = share("c3", bo.clone(), Some(Level::Write));
    let _: api::CalendarView = home.ask("ana", SHARE, "", &to_bo).await;
    let to_all = share("c4", With::Everyone {}, Some(Level::Read));
    let _: api::CalendarView = home.ask("ana", SHARE, ".everyone", &to_all).await;
    let not_all = share("c5", With::Everyone {}, None);
    let _: api::CalendarView = home.ask("ana", SHARE, ".off", &not_all).await;
    let all: api::Calendars = home.ask("ana", LIST, "", &api::List::default()).await;
    let own = all.calendars[0].id.clone();
    let of = api::List {
        of: Some(vec![dot("ana")]),
        after: None,
    };
    let _: api::Calendars = home.ask("bo", LIST, ".of", &of).await;
    let look = api::Look {
        calendar: made.id.clone(),
    };
    let _: api::CalendarView = home.ask("ana", LOOK, "", &look).await;

    // Every week, with a guest; whole days; and what is private.
    let climb = Event {
        what: What {
            place: "西山".into(),
            notes: "帶水".into(),
            remind: vec![1440, 30],
            ..timed("爬山", 6, 8, 12)
        },
        repeat: Some(Repeat {
            every: Every::Week {
                on: vec![jiff::civil::Weekday::Tuesday.into()],
            },
            interval: 1,
            until: None,
        }),
        guests: vec![dot("bo"), dot("helper")],
    };
    let add = |request: &str, event| api::Add {
        calendar: own.clone(),
        id: id(request),
        event,
    };
    let _: api::EventView = home.ask("ana", ADD, "", &add("e1", climb)).await;
    let trip = What {
        when: When::Days {
            first: day(9),
            last: day(10),
        },
        free: true,
        ..timed("出門", 9, 0, 1)
    };
    let _: api::EventView = home.ask("ana", ADD, ".days", &add("e2", once(trip))).await;
    let doctor = What {
        private: true,
        ..timed("看醫生", 7, 15, 16)
    };
    let _: api::EventView = home.quietly("ana", ADD, &add("e3", once(doctor))).await;

    let mut seen = id("e1");
    for (who, case, on, reply) in [
        ("bo", "", None, Reply::Yes),
        ("helper", ".one", Some(day(13)), Reply::No),
    ] {
        let answer = api::Answer {
            calendar: own.clone(),
            id: id(&format!("a-{who}")),
            event: id("e1"),
            seen: seen.clone(),
            on,
            answer: reply,
        };
        let changed: api::Changed = home.ask(who, ANSWER, case, &answer).await;
        seen = changed.event.unwrap().version;
    }
    let _: api::Times = home.ask("ana", BETWEEN, "", &week()).await;
    let hers = api::Between {
        calendars: Some(vec![own.clone()]),
        ..week()
    };
    // cy sees that ana is busy, and not with what.
    let _: api::Times = home.ask("cy", BETWEEN, ".busy", &hers).await;
    let busy = api::Busy {
        dots: vec![dot("ana"), dot("bo"), dot("nobody")],
        first: day(5),
        last: day(11),
        zone: ZONE.into(),
    };
    let _: api::BusyTimes = home.ask("ana", BUSY, "", &busy).await;

    // One time of it, all after some time, and all of it.
    let change = |request: &str, seen: &Id, to| api::Change {
        calendar: own.clone(),
        id: id(request),
        event: id("e1"),
        seen: seen.clone(),
        to,
    };
    let one = api::To::One {
        on: day(13),
        now: timed("爬山，晚一點", 13, 10, 14),
    };
    let changed: api::Changed = home
        .ask("ana", CHANGE, ".one", &change("h1", &seen, one))
        .await;
    let now = changed.event.unwrap();
    let get = |on| api::Get {
        calendar: own.clone(),
        event: id("e1"),
        on,
    };
    let _: api::EventView = home.ask("ana", GET, "", &get(None)).await;
    let _: api::EventView = home.ask("bo", GET, ".one", &get(Some(day(13)))).await;
    let later = Event {
        what: timed("爬北山", 20, 8, 12),
        ..now.event.clone()
    };
    let from = api::To::From {
        on: day(20),
        now: later,
    };
    let from = change("h2", &now.version, from);
    let _: api::Changed = home.ask("ana", CHANGE, ".from", &from).await;
    let now: api::EventView = home.quietly("ana", GET, &get(None)).await;
    let all = api::To::All {
        now: once(timed("爬山，只這一次", 6, 8, 12)),
    };
    let changed: api::Changed = home
        .ask("ana", CHANGE, "", &change("h3", &now.version, all))
        .await;

    let cancel = |request: &str, event: &str, seen: &Id, which| api::Cancel {
        calendar: own.clone(),
        id: id(request),
        event: id(event),
        seen: seen.clone(),
        which,
    };
    let north = api::Get {
        event: id("h2"),
        ..get(None)
    };
    let north: api::EventView = home.quietly("ana", GET, &north).await;
    let one = cancel("x1", "h2", &north.version, api::Which::One { on: day(27) });
    let left: api::Changed = home.ask("ana", CANCEL, ".one", &one).await;
    let from = api::Which::From {
        on: date(2026, 2, 10),
    };
    let from = cancel("x2", "h2", &left.event.unwrap().version, from);
    let _: api::Changed = home.ask("ana", CANCEL, ".from", &from).await;
    let version = changed.event.unwrap().version;
    let all = cancel("x3", "e1", &version, api::Which::All {});
    let _: api::Changed = home.ask("ana", CANCEL, "", &all).await;

    let delete = api::Delete {
        calendar: made.id,
        id: id("c6"),
    };
    let _: api::Deleted = home.ask("ana", DELETE, "", &delete).await;
    own
}

async fn follow(home: &mut Home, case: &str, after: Option<Cursor>) -> Heard {
    Heard::new(home.open("bo", FOLLOW, case, &api::Follow { after }).await)
}

/// bo follows: is told that he is invited, hears nothing for a while, and is
/// taken out of the household.
async fn stream(home: &mut Home, own: &CalendarId) {
    let mut heard = follow(home, "", None).await;
    let (ready, _) = heard.next::<Told>().await;
    let Told::Ready { cursor } = ready else {
        panic!("not ready first: {ready:?}")
    };
    drop(heard);

    let mut heard = follow(home, ".after", Some(cursor)).await;
    let mut told: Vec<(Told, Vec<u8>)> = vec![heard.next().await];
    let invite = api::Add {
        calendar: own.clone(),
        id: id("e4"),
        event: Event {
            guests: vec![dot("bo")],
            ..once(timed("吃飯", 8, 18, 20))
        },
    };
    let _: api::EventView = home.quietly("ana", ADD, &invite).await;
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
async fn samples_are_what_calendars_say() {
    let mut home = home();
    let own = calls(&mut home).await;
    tokio::time::timeout(Duration::from_secs(600), stream(&mut home, &own))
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
        let calendars = home.service.clone();
        calendars.call(who("ana"), method.into(), Value::Map(args))
    };
    let refused = ask(LIST, vec![(text("later"), 1.into())]).await;
    assert!(matches!(refused, Err(AppError::BadArgs(_))), "{refused:?}");
    let refused = ask("calendar.later", vec![]).await;
    assert!(matches!(refused, Err(AppError::NoSuchMethod(_))));
    // A name that breaks its rule is a fault of its own.
    let refused = ask(LOOK, vec![(text("calendar"), text(""))]).await;
    let Err(AppError::Failed(message)) = &refused else {
        panic!("{refused:?}")
    };
    assert!(message.starts_with("bad_id: "), "{message}");
}
