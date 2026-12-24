//! Calendars over a store, as a host asks them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use jiff::ToSpan;
use jiff::civil::{Date, date};
use kuri_dot_calendar::api::*;
use kuri_dot_calendar::calendars::{MAX_DAYS, MAX_DOTS, MAX_MADE, MAX_TIMES};
use kuri_dot_calendar::{
    CalendarId, Calendars, Code, Directory, Dot, Event, Every, Fault, Held, Id, Level, Repeat,
    Reply, Store, What, When, With, Zones,
};
use kuri_dot_log::directory::Apart;
use kuri_dot_log::store::{Answer as Stored, Memory};

const ZONE: &str = "Asia/Shanghai";
/// Midnight on 1 June 2027 in Shanghai, and an hour.
const JUNE: i64 = 1_811_779_200_000;
const HOUR: i64 = 3_600_000;

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

fn own(s: &str) -> CalendarId {
    CalendarId::own(&dot(s))
}

fn held(events: usize, private: usize, calendars: usize) -> Held {
    Held {
        events,
        private,
        calendars,
    }
}

fn june(day: i8) -> Date {
    date(2027, 6, day)
}

/// Everyone may be with everyone, but for the pairs in it and for `nobody`,
/// who is not there, and those who are gone.
#[derive(Default)]
struct Apartness(Mutex<Vec<(Dot, Dot)>>, Mutex<Gone>);

#[derive(Default)]
struct Gone {
    dots: Vec<Dot>,
    /// Whether the host says that their invitations stand.
    stand: bool,
}

impl Directory for Apartness {
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
        Box::pin(async move {
            let all: Vec<&Dot> = there.iter().chain(new).collect();
            for (n, dot) in all.iter().enumerate() {
                assert!(!all[..n].contains(dot), "{dot} is named twice");
            }
            let gone = self.1.lock().unwrap().dots.clone();
            let mut not_there = new.iter();
            if let Some(nobody) =
                not_there.find(|dot| dot.as_str() == "nobody" || gone.contains(dot))
            {
                return Ok(Some((nobody.clone(), nobody.clone())));
            }
            let pairs = self.0.lock().unwrap();
            let both = |a, b| all.contains(&a) && all.contains(&b);
            let apart = pairs
                .iter()
                .find(|(a, b)| both(a, b) && (new.contains(a) || new.contains(b)));
            Ok(apart.cloned())
        })
    }

    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Stored<'a, Vec<Dot>> {
        let gone = self.1.lock().unwrap().dots.clone();
        let gone = dots.iter().filter(|dot| gone.contains(dot));
        let gone: Vec<Dot> = gone.cloned().collect();
        Box::pin(async { Ok(gone) })
    }

    fn left<'a>(&'a self, dots: &'a [Dot]) -> Stored<'a, Vec<Dot>> {
        let stand = self.1.lock().unwrap().stand;
        match stand {
            true => self.gone(dots),
            false => Box::pin(async { Ok(Vec::new()) }),
        }
    }
}

struct Home {
    store: Arc<Memory>,
    directory: Arc<Apartness>,
    clock: Arc<AtomicU64>,
    it: Calendars,
}

fn calendars(store: &Arc<Memory>, directory: &Arc<Apartness>, clock: &Arc<AtomicU64>) -> Calendars {
    let clock = clock.clone();
    let clock = move || clock.fetch_add(1, Ordering::SeqCst);
    Calendars::new(store.clone(), directory.clone(), Zones::default(), clock)
}

impl Home {
    fn new() -> Home {
        let (store, directory) = Default::default();
        let clock = Arc::new(AtomicU64::new(1));
        Home {
            it: calendars(&store, &directory, &clock),
            store,
            directory,
            clock,
        }
    }

    /// Another server over the same store, as after a restart or beside it.
    fn another(&self) -> Calendars {
        calendars(&self.store, &self.directory, &self.clock)
    }

    fn part(&self, a: &str, b: &str) {
        self.directory.0.lock().unwrap().push((dot(a), dot(b)));
    }

    /// `dots` are gone, and nobody else is.
    fn go(&self, dots: &[&str], stand: bool) {
        let dots = dots.iter().map(|s| dot(s)).collect();
        *self.directory.1.lock().unwrap() = Gone { dots, stand };
    }

    async fn hand_over(&self, name: &str, from: &str, to: &str) -> Result<Held, Fault> {
        let (from, to) = (dot(from), dot(to));
        self.it.hand_over(id(name), &from, &to, june(10)).await
    }

    async fn held(&self, from: &str) -> Held {
        self.it.held(&dot(from), june(10)).await.unwrap()
    }

    async fn clear(&self, name: &str, from: &str, private: bool) -> Result<Held, Fault> {
        let from = dot(from);
        self.it.clear(id(name), &from, june(10), private).await
    }

    fn meet(&self) {
        self.directory.0.lock().unwrap().clear();
    }

    async fn add(&self, by: &str, name: &str, event: Event) -> EventView {
        self.it
            .add(&dot(by), add(&own(by), name, event))
            .await
            .unwrap()
    }

    async fn share(&self, by: &str, of: &CalendarId, with: With, level: Option<Level>) {
        let n = self.clock.fetch_add(1, Ordering::SeqCst);
        let ask = Share {
            calendar: of.clone(),
            id: id(&format!("share{n}")),
            with,
            level,
        };
        self.it.share(&dot(by), ask).await.unwrap();
    }

    async fn on(&self, by: &str, of: Option<&[CalendarId]>, first: i8, last: i8) -> Vec<TimeView> {
        let ask = between(of, first, last);
        self.it.between(&dot(by), ask).await.unwrap().times
    }

    async fn busy(&self, by: &str, of: &str) -> Option<Vec<(i64, i64, bool)>> {
        let ask = Busy {
            dots: vec![dot(of)],
            first: june(1),
            last: june(3),
            zone: ZONE.into(),
        };
        let busy = self.it.busy(&dot(by), ask).await.unwrap().dots.remove(0);
        let hours = |t: BusyTime| ((t.start - JUNE) / HOUR, (t.end - JUNE) / HOUR, t.sure);
        Some(busy.busy?.into_iter().map(hours).collect())
    }

    async fn get(&self, by: &str, of: &str, event: &str) -> Result<EventView, Fault> {
        self.it.get(&dot(by), get(&own(of), event, None)).await
    }

    async fn answer(&self, by: &str, of: &str, event: &str, on: Option<Date>, answer: Reply) {
        let seen = self.get(by, of, event).await.unwrap().version;
        let n = self.clock.fetch_add(1, Ordering::SeqCst);
        let ask = Answer {
            calendar: own(of),
            id: id(&format!("answer{n}")),
            event: id(event),
            seen,
            on,
            answer,
        };
        self.it.answer(&dot(by), ask).await.unwrap();
    }

    /// What `by` is told after `after`: the calendars, whether the list
    /// changed, and where they go on.
    async fn told(&self, by: &str, after: &Cursor) -> (Vec<CalendarId>, bool, Cursor) {
        let updates = self.it.updates(&dot(by), Some(after)).await.unwrap();
        match updates.told {
            None => (vec![], false, updates.after),
            Some(Told::Changed {
                calendars,
                list,
                cursor,
            }) => {
                assert_eq!(cursor, updates.after);
                (calendars, list, cursor)
            }
            Some(other) => panic!("{other:?}"),
        }
    }
}

fn what(title: &str, day: i8, from: i8, to: i8) -> What {
    let at = |hour| june(day).at(hour, 0, 0, 0);
    What {
        title: title.into(),
        when: When::Timed {
            start: at(from),
            end: at(to),
            zone: ZONE.into(),
        },
        place: String::new(),
        notes: String::new(),
        private: false,
        free: false,
        remind: vec![],
    }
}

fn event(what: What, guests: &[&str]) -> Event {
    Event {
        what,
        repeat: None,
        guests: guests.iter().map(|g| dot(g)).collect(),
    }
}

fn daily(what: What, guests: &[&str]) -> Event {
    Event {
        repeat: Some(Repeat {
            every: Every::Day {},
            interval: 1,
            until: None,
        }),
        ..event(what, guests)
    }
}

fn add(to: &CalendarId, name: &str, event: Event) -> Add {
    Add {
        calendar: to.clone(),
        id: id(name),
        event,
    }
}

fn change(of: &str, name: &str, event: &str, seen: &Id, to: To) -> Change {
    Change {
        calendar: own(of),
        id: id(name),
        event: id(event),
        seen: seen.clone(),
        to,
    }
}

fn cancel(of: &str, name: &str, event: &str, seen: &Id, which: Which) -> Cancel {
    Cancel {
        calendar: own(of),
        id: id(name),
        event: id(event),
        seen: seen.clone(),
        which,
    }
}

fn get(of: &CalendarId, event: &str, on: Option<Date>) -> Get {
    Get {
        calendar: of.clone(),
        event: id(event),
        on,
    }
}

fn between(of: Option<&[CalendarId]>, first: i8, last: i8) -> Between {
    Between {
        first: june(first),
        last: june(last),
        zone: ZONE.into(),
        calendars: of.map(<[_]>::to_vec),
        from: 0,
    }
}

fn with(s: &str) -> With {
    With::Dot { dot: dot(s) }
}

/// The titles with the hour each begins at, counted from the first of June;
/// `busy` for what is not seen.
fn said(times: &[TimeView]) -> Vec<String> {
    let one = |t: &TimeView| {
        let title = t.what.as_ref().map_or("busy", |what| &what.title);
        format!("{title} {}", (t.start - JUNE) / HOUR)
    };
    times.iter().map(one).collect()
}

fn code<T: std::fmt::Debug>(answer: Result<T, Fault>) -> Code {
    answer.unwrap_err().code
}

#[tokio::test]
async fn a_dot_has_a_calendar_before_anything_is_on_it() {
    let home = Home::new();
    let ana = dot("ana");
    let list = home.it.list(&ana, List::default()).await.unwrap();
    assert_eq!(list.calendars.len(), 1);
    let one = &list.calendars[0];
    assert_eq!(
        (&one.id, &one.name, one.level),
        (&own("ana"), &None, Level::Manage)
    );
    assert!(home.on("ana", None, 1, 30).await.is_empty());
    assert_eq!(home.busy("bo", "ana").await, Some(vec![]));

    let view = home
        .add("ana", "e", event(what("lunch", 1, 12, 13), &[]))
        .await;
    assert_eq!(
        (&view.version, view.change, view.at > 0),
        (&id("e"), true, true)
    );
    let on = home.on("ana", None, 1, 30).await;
    assert_eq!(said(&on), ["lunch 12"]);
    assert_eq!((on[0].end - on[0].start, on[0].days), (HOUR, None));
    // Another server comes to the same, and begins it no second time.
    let other = home.another();
    other
        .add(
            &ana,
            add(&own("ana"), "f", event(what("tea", 1, 16, 17), &[])),
        )
        .await
        .unwrap();
    assert_eq!(
        said(&home.on("ana", None, 1, 30).await),
        ["lunch 12", "tea 16"]
    );
}

#[tokio::test]
async fn what_is_sent_again_is_done_once() {
    let home = Home::new();
    let ana = dot("ana");
    let lunch = add(&own("ana"), "e", event(what("lunch", 1, 12, 13), &["bo"]));
    let first = home.it.add(&ana, lunch.clone()).await.unwrap();
    assert_eq!(home.it.add(&ana, lunch.clone()).await.unwrap(), first);
    let now = event(what("late lunch", 1, 14, 15), &["bo"]);
    let to = To::All { now };
    let late = change("ana", "c", "e", &id("e"), to);
    let changed = home.it.change(&ana, late.clone()).await.unwrap();
    // It is no longer the last version, and was the last when it was done.
    assert_eq!(home.it.change(&ana, late).await.unwrap(), changed);
    let off = cancel("ana", "x", "e", &id("c"), Which::All {});
    for _ in 0..2 {
        assert_eq!(home.it.cancel(&ana, off.clone()).await.unwrap().event, None);
    }
    let make = |name: &str| Make {
        id: id("m"),
        name: name.into(),
    };
    let made = home.it.make(&ana, make("Home")).await.unwrap();
    assert_eq!(home.it.make(&ana, make("Home")).await.unwrap(), made);
    assert_eq!(
        code(home.it.make(&ana, make("House")).await),
        Code::Conflict
    );
    let gone = Delete {
        calendar: made.id.clone(),
        id: id("d"),
    };
    for _ in 0..2 {
        home.it.delete(&ana, gone.clone()).await.unwrap();
    }
    // The same id for something else is refused, and to an outsider says
    // nothing.
    let other = add(&own("ana"), "e", event(what("tea", 1, 16, 17), &[]));
    assert_eq!(code(home.it.add(&ana, other.clone()).await), Code::Conflict);
    home.share("ana", &own("ana"), With::Everyone {}, None)
        .await;
    assert_eq!(code(home.it.add(&dot("eve"), other).await), Code::NotFound);
}

#[tokio::test]
async fn what_one_is_invited_to_is_on_their_own() {
    let home = Home::new();
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo", "cy"]))
        .await;
    home.add("ana", "f", event(what("dentist", 1, 11, 12), &[]))
        .await;
    let on = home.on("bo", None, 1, 1).await;
    assert_eq!(said(&on), ["plan 9"], "and nothing else of hers");
    let brief = on[0].what.as_ref().unwrap();
    assert_eq!((&on[0].on, &brief.calendar), (&own("bo"), &own("ana")));
    assert_eq!(
        (brief.invited, brief.answer, brief.change),
        (true, None, false)
    );

    home.answer("bo", "ana", "e", None, Reply::Yes).await;
    let on = home.on("bo", None, 1, 1).await;
    assert_eq!(on[0].what.as_ref().unwrap().answer, Some(Reply::Yes));
    // Everyone invited sees who comes.
    let seen = home.get("cy", "ana", "e").await.unwrap();
    let guest = |of: &str, answer| Guest {
        dot: dot(of),
        answer,
    };
    assert_eq!(
        seen.guests,
        [guest("bo", Some(Reply::Yes)), guest("cy", None)]
    );
    // The one who is not learns no more than of what is not there.
    let there = home.get("eve", "ana", "e").await.unwrap_err();
    assert_eq!(there, home.get("eve", "ana", "never").await.unwrap_err());
    assert_eq!(there, home.get("eve", "nobody", "e").await.unwrap_err());

    // No longer invited, nothing of it is left.
    let to = To::All {
        now: event(what("plan", 1, 9, 10), &["cy"]),
    };
    home.it
        .change(&dot("ana"), change("ana", "c", "e", &id("e"), to))
        .await
        .unwrap();
    assert!(home.on("bo", None, 1, 1).await.is_empty());
    assert_eq!(code(home.get("bo", "ana", "e").await), Code::NotFound);
}

#[tokio::test]
async fn others_see_when_and_not_what() {
    let home = Home::new();
    let mut free = what("birthday", 1, 7, 8);
    free.free = true;
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo"]))
        .await;
    home.add("ana", "f", event(what("review", 1, 10, 11), &[]))
        .await;
    home.add("ana", "g", event(free, &[])).await;
    home.add("bo", "h", event(what("nap", 1, 13, 14), &[]))
        .await;
    // What touches is one, and hers are hers.
    assert_eq!(home.busy("cy", "ana").await, Some(vec![(9, 11, true)]));
    // Bo may come, and then does, and then does not.
    let nap = (13, 14, true);
    assert_eq!(home.busy("cy", "bo").await, Some(vec![(9, 10, false), nap]));
    home.answer("bo", "ana", "e", None, Reply::Yes).await;
    assert_eq!(home.busy("cy", "bo").await, Some(vec![(9, 10, true), nap]));
    home.answer("bo", "ana", "e", None, Reply::No).await;
    assert_eq!(home.busy("cy", "bo").await, Some(vec![nap]));
    // Looked at as a calendar it says the same, and no more.
    let on = home.on("cy", Some(&[own("bo")]), 1, 1).await;
    assert_eq!(said(&on), ["busy 13"]);
    let on = home.on("cy", Some(&[own("ana")]), 1, 1).await;
    assert_eq!(said(&on), ["busy 9", "busy 10"]);
    let text = serde_json::to_string(&on).unwrap();
    assert!(
        !text.contains("plan") && !text.contains(ZONE) && !text.contains("\"e\""),
        "{text}"
    );
    // Bo still sees what he does not come to.
    assert_eq!(said(&home.on("bo", None, 1, 1).await), ["plan 9", "nap 13"]);

    // She says that nobody sees it: then it is as if there were no such dot.
    home.share("ana", &own("ana"), With::Everyone {}, None)
        .await;
    assert_eq!(home.busy("cy", "ana").await, None);
    assert_eq!(home.busy("cy", "nobody").await, None);
    let of = async |who: &str| {
        let ask = between(Some(&[own(who)]), 1, 1);
        home.it.between(&dot("cy"), ask).await
    };
    assert_eq!(
        of("ana").await.unwrap_err(),
        of("nobody").await.unwrap_err()
    );
}

/// Whoever searches finds what they see all of, and is not told of the rest.
#[tokio::test]
async fn what_one_sees_is_found_by_what_it_says() {
    let home = Home::new();
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo"]))
        .await;
    home.add("ana", "f", daily(what("plans", 3, 10, 11), &[]))
        .await;
    home.add("ana", "g", event(what("nap", 2, 10, 11), &[]))
        .await;
    let find = async |who: &str, most: usize| {
        let holds = |what: &What| what.title.contains("plan");
        let found = home.it.find(&dot(who), holds, most).await.unwrap();
        let said = found.iter().map(|e| (e.id.to_string(), e.on.is_some()));
        said.collect::<Vec<_>>()
    };
    let (e, f) = (("e".to_owned(), false), ("f".to_owned(), false));
    assert_eq!(find("ana", 9).await, [f.clone(), e.clone()]);
    assert_eq!(find("ana", 1).await, std::slice::from_ref(&f));
    assert_eq!(find("bo", 9).await, std::slice::from_ref(&e));
    assert_eq!(find("cy", 9).await, []);

    // One of its times says so and the others do not.
    let nap = home
        .add("ana", "h", daily(what("nap", 5, 13, 14), &[]))
        .await;
    let one = To::One {
        on: june(6),
        now: what("plan b", 6, 13, 14),
    };
    let ask = change("ana", "c", "h", &nap.version, one);
    home.it.change(&dot("ana"), ask).await.unwrap();
    let h = ("h".to_owned(), true);
    assert_eq!(find("ana", 9).await, [h, f, e]);

    // Shared, it is found by all of it or, where only its times are, not.
    let calendar = own("ana");
    home.share("ana", &calendar, with("cy"), Some(Level::Busy))
        .await;
    assert_eq!(find("cy", 9).await, []);
    home.share("ana", &calendar, with("cy"), Some(Level::Read))
        .await;
    assert_eq!(find("cy", 9).await.len(), 3);
    home.part("ana", "cy");
    assert_eq!(find("cy", 9).await, []);
}

#[tokio::test]
async fn whoever_keeps_ones_calendar_sees_what_one_is_invited_to() {
    let home = Home::new();
    home.share("bo", &own("bo"), with("helper"), Some(Level::Write))
        .await;
    home.share("bo", &own("bo"), with("reader"), Some(Level::Read))
        .await;
    let mut private = what("surprise", 1, 15, 16);
    private.private = true;
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo"]))
        .await;
    home.add("ana", "p", event(private, &["bo"])).await;
    home.add("bo", "h", event(what("nap", 1, 13, 14), &[]))
        .await;
    let bos = [own("bo")];
    let on = home.on("helper", None, 1, 1).await;
    assert_eq!(said(&on), ["plan 9", "nap 13", "surprise 15"]);
    let may: Vec<bool> = on.iter().map(|t| t.what.as_ref().unwrap().change).collect();
    assert_eq!(
        may,
        [false, true, false],
        "what is ana's stays hers to change"
    );
    let on = home.on("reader", Some(&bos), 1, 1).await;
    assert_eq!(said(&on), ["plan 9", "nap 13", "busy 15"]);
    assert!(home.get("helper", "ana", "p").await.is_ok());
    assert!(home.get("reader", "ana", "e").await.is_ok());
    assert_eq!(code(home.get("reader", "ana", "p").await), Code::NotFound);
    // It writes on his as on its own, and he sees it.
    let ask = add(&own("bo"), "k", event(what("gym", 1, 18, 19), &[]));
    home.it.add(&dot("helper"), ask).await.unwrap();
    assert_eq!(home.get("bo", "bo", "k").await.unwrap().by, dot("helper"));
    let to = To::All {
        now: event(what("mine", 1, 9, 10), &[]),
    };
    let ask = change("ana", "c", "e", &id("e"), to);
    assert_eq!(
        code(home.it.change(&dot("helper"), ask).await),
        Code::NotFound
    );
}

#[tokio::test]
async fn on_two_calendars_it_is_told_of_once() {
    let home = Home::new();
    let make = Make {
        id: id("m"),
        name: "Home".into(),
    };
    let house = home.it.make(&dot("ana"), make).await.unwrap().id;
    home.share("ana", &house, with("bo"), Some(Level::Read))
        .await;
    let ask = add(
        &house,
        "e",
        event(what("dinner", 1, 18, 19), &["bo", "ana"]),
    );
    home.it.add(&dot("ana"), ask).await.unwrap();
    for by in ["ana", "bo"] {
        let on = home.on(by, None, 1, 1).await;
        assert_eq!(said(&on), ["dinner 18"]);
        assert_eq!(on[0].on, house);
        let on = home.on(by, Some(&[own(by)]), 1, 1).await;
        assert_eq!((said(&on), &on[0].on), (vec!["dinner 18".into()], &own(by)));
    }
}

#[tokio::test]
async fn nobody_is_brought_to_who_they_may_not_be_with() {
    let home = Home::new();
    home.part("ana", "eve");
    home.part("bo", "kit");
    let ana = dot("ana");
    let ask =
        |name: &str, guests: &[&str]| add(&own("ana"), name, event(what("x", 1, 9, 10), guests));
    for guests in [&["eve"][..], &["bo", "kit"], &["nobody"]] {
        assert_eq!(
            code(home.it.add(&ana, ask("e", guests)).await),
            Code::Unreachable
        );
    }
    assert!(
        home.on("ana", None, 1, 1).await.is_empty(),
        "nothing was written"
    );
    home.it.add(&ana, ask("e", &["bo"])).await.unwrap();
    let now = event(what("x", 1, 9, 10), &["bo", "kit"]);
    let to = change("ana", "c", "e", &id("e"), To::All { now });
    assert_eq!(code(home.it.change(&ana, to).await), Code::Unreachable);
    let share = Share {
        calendar: own("ana"),
        id: id("s"),
        with: with("eve"),
        level: Some(Level::Busy),
    };
    assert_eq!(code(home.it.share(&ana, share).await), Code::Unreachable);

    // Kept apart later, neither has anything of the other's any more, though
    // it was shared and they were invited; and has it again if they may be.
    home.share("ana", &own("ana"), with("bo"), Some(Level::Write))
        .await;
    home.part("ana", "bo");
    assert!(home.on("bo", None, 1, 1).await.is_empty());
    assert_eq!(home.busy("bo", "ana").await, None);
    assert_eq!(code(home.get("bo", "ana", "e").await), Code::NotFound);
    let more = add(&own("ana"), "f", event(what("y", 1, 9, 10), &[]));
    assert_eq!(code(home.it.add(&dot("bo"), more).await), Code::NotFound);
    assert_eq!(
        home.it
            .list(&dot("bo"), List::default())
            .await
            .unwrap()
            .calendars
            .len(),
        1
    );
    home.meet();
    assert_eq!(said(&home.on("bo", None, 1, 1).await), ["x 9"]);
}

/// Bo and kit are kept from one another, and ana from neither: a child and
/// an agent, say, with ana's calendars between them. Each test goes both
/// ways.
const BOTH_WAYS: [(&str, &str); 2] = [("bo", "kit"), ("kit", "bo")];

fn parted() -> Home {
    let home = Home::new();
    home.part("bo", "kit");
    home
}

#[tokio::test]
async fn nobody_invites_who_they_are_kept_from_on_anothers_calendar() {
    for (one, other) in BOTH_WAYS {
        let home = parted();
        let ana = own("ana");
        home.share("ana", &ana, with(one), Some(Level::Manage))
            .await;
        let ask = |name: &str, guests: &[&str]| add(&ana, name, event(what("x", 1, 9, 10), guests));
        let invite = home.it.add(&dot(one), ask("e", &[other])).await;
        assert_eq!(code(invite), Code::Unreachable);
        let share = Share {
            calendar: ana.clone(),
            id: id("s"),
            with: with(other),
            level: Some(Level::Read),
        };
        assert_eq!(
            code(home.it.share(&dot(one), share).await),
            Code::Unreachable
        );

        // Nor does ana, to what one of them wrote, or wrote some of.
        home.it.add(&dot(one), ask("e", &[])).await.unwrap();
        home.add("ana", "f", event(what("y", 1, 11, 12), &[])).await;
        let now = event(what("z", 1, 11, 12), &[]);
        let to = change("ana", "c1", "f", &id("f"), To::All { now });
        home.it.change(&dot(one), to).await.unwrap();
        for (name, seen) in [("e", "e"), ("f", "c1")] {
            let now = event(what("x", 1, 9, 10), &[other]);
            let to = change("ana", &format!("{name}2"), name, &id(seen), To::All { now });
            let brought = home.it.change(&dot("ana"), to).await;
            assert_eq!(code(brought), Code::Unreachable, "{name}");
        }
        assert!(home.on(other, None, 1, 1).await.is_empty());

        // Nor is what the other is invited to changed by the one: they see
        // it, and not that the other is there.
        home.add("ana", "g", event(what("w", 1, 14, 15), &["cy", other]))
            .await;
        let seen = home.get(one, "ana", "g").await.unwrap();
        assert_eq!((seen.event.guests, seen.change), (vec![dot("cy")], false));
        assert_eq!(seen.guests.len(), 1);
        let day = [own("ana")];
        let day = home.on(one, Some(&day), 1, 1).await;
        let brief = day.last().unwrap().what.as_ref().unwrap();
        assert_eq!((brief.guests, brief.change), (1, false));
        let now = event(what("w", 1, 14, 15), &[]);
        let to = change("ana", "g2", "g", &id("g"), To::All { now });
        assert_eq!(code(home.it.change(&dot(one), to).await), Code::NotAllowed);
        let off = cancel("ana", "g3", "g", &id("g"), Which::All {});
        assert_eq!(code(home.it.cancel(&dot(one), off).await), Code::NotAllowed);
        // For ana all is as it was.
        let seen = home.get("ana", "ana", "g").await.unwrap();
        assert_eq!((seen.guests.len(), seen.change), (2, true));
    }
}

#[tokio::test]
async fn what_one_wrote_is_not_shown_to_who_is_kept_from_them() {
    for (one, other) in BOTH_WAYS {
        let home = parted();
        let make = Make {
            id: id("family"),
            name: "Family".into(),
        };
        let family = home.it.make(&dot("ana"), make).await.unwrap().id;
        home.share("ana", &family, with(one), Some(Level::Manage))
            .await;
        // By name or as one of everyone, it comes to the same.
        let all = match one {
            "bo" => with(other),
            _ => With::Everyone {},
        };
        home.share("ana", &family, all, Some(Level::Write)).await;
        let day = std::slice::from_ref(&family);

        let put = add(&family, "a", event(what("ana's", 1, 8, 9), &[]));
        home.it.add(&dot("ana"), put).await.unwrap();
        let mut its = daily(what("one's", 1, 9, 10), &[]);
        its.what.notes = "between us".into();
        home.it
            .add(&dot(one), add(&family, "e", its.clone()))
            .await
            .unwrap();
        let sees = async |by: &str| said(&home.on(by, Some(day), 1, 1).await);
        assert_eq!(sees(other).await, ["ana's 8"]);
        for by in ["ana", one] {
            assert_eq!(sees(by).await, ["ana's 8", "one's 9"]);
        }
        let ask = || get(&family, "e", None);
        let refused = home.it.get(&dot(other), ask()).await;
        assert_eq!(code(refused), Code::NotFound);

        // Whoever puts it otherwise leaves some of it as it was: all of it
        // is still kept from them, and what is split off it.
        let to = |by: &str, name: &str, seen: &str, to: To| {
            let mut ask = change("ana", name, "e", &id(seen), to);
            ask.calendar = family.clone();
            let by = dot(by);
            let home = &home;
            async move { home.it.change(&by, ask).await }
        };
        its.what.title = "ana's now".into();
        let now = its.clone();
        to("ana", "c1", "e", To::All { now }).await.unwrap();
        let mut now = its.clone();
        now.what = what("split", 2, 9, 10);
        now.what.notes = "between us".into();
        let from = To::From { on: june(2), now };
        to("ana", "c2", "c1", from).await.unwrap();
        assert_eq!(sees(other).await, ["ana's 8"]);
        assert!(home.on(other, Some(day), 2, 2).await.is_empty());
        assert_eq!(said(&home.on("ana", Some(day), 2, 2).await), ["split 33"]);
        // It cannot be changed by who does not see it.
        let now = its.clone();
        let blind = to(other, "c3", "c2", To::All { now }).await;
        assert_eq!(code(blind), Code::NotFound);

        // One time of ana's that the one changed takes ana's with it.
        let when = what("ana's", 1, 8, 9);
        let put = add(&family, "d", daily(when, &[]));
        home.it.add(&dot("ana"), put).await.unwrap();
        assert_eq!(sees(other).await.len(), 2);
        let mut once = change(
            "ana",
            "d1",
            "d",
            &id("d"),
            To::One {
                on: june(1),
                now: what("one's again", 1, 8, 9),
            },
        );
        once.calendar = family.clone();
        home.it.change(&dot(one), once).await.unwrap();
        assert_eq!(sees(other).await, ["ana's 8"]);

        // What the calendar is called is something written, too.
        let name = Name {
            calendar: family.clone(),
            id: id("n"),
            name: "hello there".into(),
        };
        home.it.name(&dot(one), name).await.unwrap();
        let look = async |by: &str| {
            let calendar = family.clone();
            home.it.look(&dot(by), Look { calendar }).await.unwrap()
        };
        assert_eq!(look("ana").await.name.unwrap(), "hello there");
        assert_eq!(look(other).await.name.unwrap(), "Family");
        // Who manages it is not told of the other.
        let shared = look(one).await.shared.unwrap().dots;
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].dot, dot(one));
    }
}

#[tokio::test]
async fn an_invitation_on_anothers_calendar_says_when_and_not_what() {
    for (one, other) in BOTH_WAYS {
        let home = parted();
        home.share("ana", &own("ana"), With::Everyone {}, Some(Level::Read))
            .await;
        home.add(one, "e", event(what("ours", 1, 9, 10), &["ana"]))
            .await;
        let day = [own("ana")];
        for by in ["cy", "ana"] {
            assert_eq!(said(&home.on(by, Some(&day), 1, 1).await), ["ours 9"]);
        }
        let seen = home.on(other, Some(&day), 1, 1).await;
        assert_eq!(said(&seen), ["busy 9"]);
        assert_eq!(seen[0].on, own("ana"));
        assert_eq!(home.busy(other, "ana").await.unwrap(), [(9, 10, false)]);
        assert_eq!(code(home.get(other, one, "e").await), Code::NotFound);
        assert_eq!(home.get("cy", one, "e").await.unwrap().by, dot(one));

        // As what they put there themselves does.
        home.share("ana", &own("ana"), with(one), Some(Level::Write))
            .await;
        let there = add(&own("ana"), "f", event(what("there", 1, 11, 12), &[]));
        home.it.add(&dot(one), there).await.unwrap();
        let seen = home.on(other, Some(&day), 1, 1).await;
        assert_eq!(said(&seen), ["busy 9", "busy 11"]);
        assert_eq!(code(home.get(other, "ana", "f").await), Code::NotFound);
    }
}

#[tokio::test]
async fn an_event_is_changed_at_some_of_its_times() {
    let home = Home::new();
    let ana = dot("ana");
    home.add("ana", "e", daily(what("run", 1, 7, 8), &["bo"]))
        .await;
    let to = To::One {
        on: june(2),
        now: what("run", 2, 18, 19),
    };
    let ask = change("ana", "one", "e", &id("e"), to);
    let view = home.it.change(&ana, ask).await.unwrap().event.unwrap();
    assert_eq!((view.version, view.apart), (id("one"), vec![june(2)]));
    let which = Which::One { on: june(3) };
    home.it
        .cancel(&ana, cancel("ana", "off", "e", &id("one"), which))
        .await
        .unwrap();
    assert_eq!(
        said(&home.on("bo", None, 1, 4).await),
        ["run 7", "run 42", "run 79"]
    );
    // One of its times, as it is.
    let one = |on| home.it.get(&ana, get(&own("ana"), "e", Some(on)));
    let when = |day, from, to| what("", day, from, to).when;
    assert_eq!(
        one(june(2)).await.unwrap().on.unwrap().what.when,
        when(2, 18, 19)
    );
    assert_eq!(
        one(june(4)).await.unwrap().on.unwrap().what.when,
        when(4, 7, 8)
    );
    assert_eq!(code(one(june(3)).await), Code::NotFound);

    let to = To::From {
        on: june(4),
        now: daily(what("swim", 4, 7, 8), &["bo"]),
    };
    let ask = change("ana", "later", "e", &id("off"), to);
    let view = home.it.change(&ana, ask).await.unwrap().event.unwrap();
    assert_eq!(
        (&view.id, &view.event.what.title),
        (&id("later"), &"swim".to_string())
    );
    let all = ["run 7", "run 42", "swim 79", "swim 103"];
    assert_eq!(said(&home.on("bo", None, 1, 5).await), all);
    let which = Which::From { on: june(5) };
    home.it
        .cancel(&ana, cancel("ana", "end", "later", &id("later"), which))
        .await
        .unwrap();
    assert_eq!(said(&home.on("bo", None, 1, 30).await), all[..3]);
}

#[tokio::test]
async fn of_two_servers_that_change_it_at_once_one_is_refused() {
    let home = Home::new();
    home.add("ana", "e", event(what("plan", 1, 9, 10), &[]))
        .await;
    home.share("ana", &own("ana"), with("bo"), Some(Level::Write))
        .await;
    let other = home.another();
    for n in 0..20 {
        let seen = home.get("ana", "ana", "e").await.unwrap().version;
        let ask = |by: &str| {
            let title = format!("{by} {n}");
            let to = To::All {
                now: event(what(&title, 1, 9, 10), &[]),
            };
            change("ana", &format!("{by}{n}"), "e", &seen, to)
        };
        let (ana, bo) = (dot("ana"), dot("bo"));
        let (a, b) = tokio::join!(
            home.it.change(&ana, ask("ana")),
            other.change(&bo, ask("bo"))
        );
        let (won, lost) = if a.is_ok() { (a, b) } else { (b, a) };
        let won = won.unwrap().event.unwrap();
        assert_eq!(code(lost), Code::Changed);
        assert_eq!(home.get("ana", "ana", "e").await.unwrap(), won);
    }
}

#[tokio::test]
async fn whoever_follows_is_told_what_to_read_again() {
    let home = Home::new();
    let start = home.it.updates(&dot("bo"), None).await.unwrap();
    assert_eq!(start.told, None);
    // What is not his is not told of.
    home.add("ana", "f", event(what("dentist", 1, 11, 12), &[]))
        .await;
    let (none, list, at) = home.told("bo", &start.after).await;
    assert_eq!((none, list), (vec![], false));
    assert_ne!(at, start.after, "and he need not look there again");
    // Invited, answered by another, and no longer invited: each time.
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo", "cy"]))
        .await;
    let (own_, list, at) = home.told("bo", &at).await;
    assert_eq!((own_, list), (vec![own("bo")], false));
    home.answer("cy", "ana", "e", None, Reply::Yes).await;
    let (own_, _, at) = home.told("bo", &at).await;
    assert_eq!(own_, [own("bo")]);
    let to = To::All {
        now: event(what("plan", 1, 9, 10), &["cy"]),
    };
    home.it
        .change(&dot("ana"), change("ana", "c", "e", &id("e"), to))
        .await
        .unwrap();
    let (own_, _, at) = home.told("bo", &at).await;
    assert_eq!(own_, [own("bo")]);
    // Shared with him, it is on his list, and then not.
    home.share("ana", &own("ana"), with("bo"), Some(Level::Read))
        .await;
    let (shared, list, at) = home.told("bo", &at).await;
    assert_eq!((shared, list), (vec![own("ana")], true));
    home.share("ana", &own("ana"), with("bo"), None).await;
    let (none, list, at) = home.told("bo", &at).await;
    assert_eq!((none, list), (vec![], true));
    // Deleted, for everyone who had it.
    let make = Make {
        id: id("m"),
        name: "Home".into(),
    };
    let house = home.it.make(&dot("ana"), make).await.unwrap().id;
    let (_, list, at) = home.told("bo", &at).await;
    assert!(!list);
    home.share("ana", &house, With::Everyone {}, Some(Level::Read))
        .await;
    let (open, list, at) = home.told("bo", &at).await;
    assert_eq!((open, list), (vec![house.clone()], true));
    let gone = Delete {
        calendar: house,
        id: id("d"),
    };
    home.it.delete(&dot("ana"), gone).await.unwrap();
    let (none, list, at) = home.told("bo", &at).await;
    assert_eq!((none, list), (vec![], true));
    // Another server gives the same cursors; one from later is refused.
    assert_eq!(
        home.another()
            .updates(&dot("bo"), None)
            .await
            .unwrap()
            .after,
        at
    );
    let later = Cursor((at.0.parse::<u64>().unwrap() + 1).to_string());
    let asked = home.it.updates(&dot("bo"), Some(&later)).await;
    assert_eq!(code(asked), Code::ResumeExpired);
    let bad = home.it.updates(&dot("bo"), Some(&Cursor("x".into()))).await;
    assert_eq!(code(bad), Code::BadRequest);
    // And who waits is woken.
    let (wait, _) = tokio::join!(
        home.it.changed(&at),
        home.add("ana", "g", event(what("tea", 1, 16, 17), &[]))
    );
    wait.unwrap();
}

#[tokio::test]
async fn each_has_the_calendars_that_are_theirs() {
    let home = Home::new();
    let make = |name: &str| Make {
        id: id(name),
        name: name.into(),
    };
    let house = home.it.make(&dot("ana"), make("house")).await.unwrap().id;
    let team = home.it.make(&dot("ana"), make("team")).await.unwrap().id;
    home.share("ana", &house, with("bo"), Some(Level::Manage))
        .await;
    home.share("ana", &team, With::Everyone {}, Some(Level::Read))
        .await;
    let list = async |by: &str, of: Option<&[&str]>| {
        let of = of.map(|of| of.iter().map(|d| dot(d)).collect());
        let list = home
            .it
            .list(&dot(by), List { of, after: None })
            .await
            .unwrap();
        let one = |c: CalendarView| (c.name.unwrap_or(c.owner.to_string()), c.level);
        let mut list: Vec<_> = list.calendars.into_iter().map(one).collect();
        list[1..].sort();
        list
    };
    let its = |name: &str, level| (name.to_string(), level);
    let (read, manage) = (Level::Read, Level::Manage);
    assert_eq!(
        list("bo", None).await,
        [its("bo", manage), its("house", manage), its("team", read)]
    );
    assert_eq!(
        list("cy", None).await,
        [its("cy", manage), its("team", read)]
    );
    // Someone's own, by who they are.
    assert_eq!(
        list("bo", Some(&["ana", "nobody"])).await,
        [its("ana", Level::Busy)]
    );
    // Only who may share it is told with whom it is.
    let look = |by: &str, of: &CalendarId| {
        let (by, calendar) = (dot(by), of.clone());
        let it = &home.it;
        async move { it.look(&by, Look { calendar }).await }
    };
    let shared = look("bo", &house).await.unwrap().shared.unwrap();
    assert_eq!((shared.everyone, shared.dots.len()), (None, 1));
    assert_eq!(look("cy", &team).await.unwrap().shared, None);
    let unknown = CalendarId::made(&dot("ana"), &id("never"));
    assert_eq!(
        look("cy", &house).await.unwrap_err(),
        look("cy", &unknown).await.unwrap_err()
    );
    // A page at a time.
    let first = home
        .it
        .list(&dot("bo"), List::default())
        .await
        .unwrap()
        .calendars;
    let after = List {
        of: None,
        after: Some(first[1].id.clone()),
    };
    assert_eq!(
        home.it.list(&dot("bo"), after).await.unwrap().calendars,
        first[2..]
    );
}

#[tokio::test]
async fn whole_days_are_those_of_who_looks() {
    let home = Home::new();
    let mut trip = what("trip", 1, 0, 1);
    trip.when = When::Days {
        first: june(1),
        last: june(2),
    };
    home.add("ana", "e", event(trip, &[])).await;
    home.add("ana", "f", event(what("call", 1, 0, 1), &[]))
        .await;
    let on = home.on("ana", None, 1, 1).await;
    assert_eq!(said(&on), ["trip 0", "call 0"], "whole days come first");
    assert_eq!(
        (on[0].days, on[0].end),
        (Some((june(1), june(2))), JUNE + 48 * HOUR)
    );
    let there = Between {
        zone: "America/New_York".into(),
        ..between(None, 1, 1)
    };
    let on = home.it.between(&dot("ana"), there).await.unwrap().times;
    // The call is on the last day of May there.
    assert_eq!(said(&on), ["trip 12"]);
}

#[tokio::test]
async fn there_is_an_end_to_what_is_asked() {
    let home = Home::new();
    let ana = dot("ana");
    let ask = |days: i32, dots: usize| {
        let last = june(1).checked_add((days - 1).days()).unwrap();
        let dots = (0..dots).map(|n| dot(&format!("d{n}"))).collect();
        (
            Between {
                last,
                ..between(None, 1, 1)
            },
            Busy {
                dots,
                first: june(1),
                last,
                zone: ZONE.into(),
            },
        )
    };
    home.it.between(&ana, ask(MAX_DAYS, 0).0).await.unwrap();
    assert_eq!(
        code(home.it.between(&ana, ask(MAX_DAYS + 1, 0).0).await),
        Code::BadRequest
    );
    home.it.busy(&ana, ask(35, MAX_DOTS).1).await.unwrap();
    assert_eq!(
        code(home.it.busy(&ana, ask(36, 1).1).await),
        Code::BadRequest
    );
    assert_eq!(
        code(home.it.busy(&ana, ask(1, MAX_DOTS + 1).1).await),
        Code::BadRequest
    );
    let nowhere = Between {
        zone: "Mars/Base".into(),
        ..between(None, 1, 1)
    };
    assert_eq!(code(home.it.between(&ana, nowhere).await), Code::BadTime);
    let mut mars = event(what("x", 1, 9, 10), &[]);
    let When::Timed { zone, .. } = &mut mars.what.when else {
        unreachable!()
    };
    *zone = "Mars/Base".into();
    assert_eq!(
        code(home.it.add(&ana, add(&own("ana"), "x", mars)).await),
        Code::BadTime
    );

    for n in 0..11 {
        home.add("ana", &format!("e{n}"), daily(what("x", 1, 9, 10), &[]))
            .await;
    }
    let first = home.it.between(&ana, ask(MAX_DAYS, 0).0).await.unwrap();
    assert_eq!(
        (first.times.len(), first.next),
        (MAX_TIMES, Some(MAX_TIMES as u32))
    );
    let rest = Between {
        from: first.next.unwrap(),
        ..ask(MAX_DAYS, 0).0
    };
    let rest = home.it.between(&ana, rest).await.unwrap();
    assert_eq!(
        (rest.times.len(), rest.next),
        (11 * MAX_DAYS as usize - MAX_TIMES, None)
    );
    assert!(!first.times.contains(&rest.times[0]));

    for n in 0..MAX_MADE {
        let make = Make {
            id: id(&format!("m{n}")),
            name: "x".into(),
        };
        home.it.make(&ana, make).await.unwrap();
    }
    let make = Make {
        id: id("more"),
        name: "x".into(),
    };
    assert_eq!(code(home.it.make(&ana, make).await), Code::BadRequest);
}

#[tokio::test]
async fn one_log_that_does_not_read_holds_up_nobody_else() {
    let home = Home::new();
    home.add("ana", "e", event(what("plan", 1, 9, 10), &["bo"]))
        .await;
    home.add("bo", "h", event(what("nap", 1, 13, 14), &[]))
        .await;
    let log = "calendar/own_ana";
    home.store
        .append(log, "later", r#"{"from":"later"}"#)
        .await
        .unwrap();
    // As far as it reads, what it says of others is still so.
    assert_eq!(said(&home.on("bo", None, 1, 1).await), ["plan 9", "nap 13"]);
    assert_eq!(
        said(&home.on("ana", None, 1, 1).await),
        Vec::<String>::new()
    );
    let ask = between(Some(&[own("ana")]), 1, 1);
    assert_eq!(code(home.it.between(&dot("ana"), ask).await), Code::Storage);
    let more = add(&own("ana"), "f", event(what("tea", 1, 16, 17), &[]));
    assert_eq!(code(home.it.add(&dot("ana"), more).await), Code::Storage);
    // Another's log, and one with no calendar's name, is not read at all.
    home.store.append("talk/x", "x", "not ours").await.unwrap();
    home.store
        .append("calendar/x", "x", "not ours")
        .await
        .unwrap();
    home.add("bo", "k", event(what("gym", 1, 18, 19), &[]))
        .await;
}

/// Ana calls on Bo and Cy every day, and has things of her own. She goes on
/// the tenth.
async fn left() -> Home {
    let home = Home::new();
    home.add(
        "ana",
        "daily",
        daily(what("daily", 1, 9, 10), &["bo", "cy"]),
    )
    .await;
    home.add("ana", "dentist", event(what("dentist", 20, 9, 10), &[]))
        .await;
    home.add("ana", "past", event(what("past", 9, 14, 15), &["bo"]))
        .await;
    home.add("ana", "last", event(what("last", 10, 14, 15), &["bo"]))
        .await;
    home.answer("bo", "ana", "daily", None, Reply::Yes).await;
    home.go(&["ana"], true);
    home
}

#[tokio::test]
async fn what_someone_gone_called_stands_for_who_is_invited() {
    let home = left().await;
    let on = home.on("bo", None, 9, 10).await;
    assert_eq!(
        said(&on),
        ["daily 201", "past 206", "daily 225", "last 230"]
    );
    for time in &on {
        let brief = time.what.as_ref().unwrap();
        assert!(brief.left && !brief.change);
        assert_eq!(brief.organiser, dot("ana"));
    }
    let daily = home.get("bo", "ana", "daily").await.unwrap();
    assert!(daily.left && !daily.change);
    // Nobody changes it, and who is invited still answers.
    let seen = &daily.version;
    let off = cancel("ana", "off", "daily", seen, Which::All {});
    let off = home.it.cancel(&dot("bo"), off).await;
    assert_eq!(code(off), Code::NotAllowed);
    home.answer("cy", "ana", "daily", None, Reply::No).await;
    // Who is not invited sees nothing of hers, nor who is of the rest.
    assert_eq!(code(home.get("di", "ana", "daily").await), Code::NotFound);
    assert_eq!(code(home.get("bo", "ana", "dentist").await), Code::NotFound);
    let bo = dot("bo");
    let hers = home.it.look(
        &bo,
        Look {
            calendar: own("ana"),
        },
    );
    assert_eq!(code(hers.await), Code::NotFound);
    // Of a host that does not say so, nothing of hers is there.
    home.go(&["ana"], false);
    assert!(home.on("bo", None, 9, 10).await.is_empty());
    assert_eq!(code(home.get("bo", "ana", "daily").await), Code::NotFound);
}

#[tokio::test]
async fn someone_takes_over_what_others_are_invited_to() {
    let home = left().await;
    let bo = home.it.updates(&dot("bo"), None).await.unwrap().after;
    let di = home.it.updates(&dot("di"), None).await.unwrap().after;
    assert_eq!(home.held("ana").await, held(2, 0, 0));
    assert_eq!(
        home.hand_over("h", "ana", "di").await.unwrap(),
        held(2, 0, 0)
    );
    assert_eq!(home.held("ana").await, held(0, 0, 0));
    assert_eq!(home.told("bo", &bo).await.0, [own("bo")]);
    assert_eq!(home.told("di", &di).await.0, [own("di")]);

    // It is on Di's own calendar, to change, and keeps Di busy; what was over
    // and what was nobody else's is not.
    let on = home.on("di", None, 9, 20).await;
    assert!(on.iter().all(|t| t.what.as_ref().unwrap().change));
    let named = |title: &str| said(&on).iter().filter(|s| s.starts_with(title)).count();
    assert_eq!((named("daily"), named("last"), on.len()), (12, 1, 13));
    assert_eq!(home.busy("bo", "di").await.unwrap()[0], (9, 10, true));
    assert_eq!(code(home.get("di", "ana", "dentist").await), Code::NotFound);
    assert_eq!(code(home.get("di", "ana", "past").await), Code::NotFound);
    let more = add(&own("ana"), "more", event(what("more", 11, 1, 2), &[]));
    let more = home.it.add(&dot("di"), more).await;
    assert_eq!(code(more), Code::NotFound);

    // What was answered stands, and Bo changes it as little as before.
    let daily = home.get("bo", "ana", "daily").await.unwrap();
    assert_eq!((&daily.organiser, daily.left), (&dot("di"), false));
    assert_eq!(daily.guests[0].answer, Some(Reply::Yes));
    let off = |name| cancel("ana", name, "daily", &daily.version, Which::All {});
    let by_bo = home.it.cancel(&dot("bo"), off("b")).await;
    assert_eq!(code(by_bo), Code::NotAllowed);

    // From a day on it is another, which is Di's too. Ana is not to be
    // invited, nor Di to what is theirs.
    let later = |guests: &[&str]| To::From {
        on: june(15),
        now: self::daily(what("later", 15, 11, 12), guests),
    };
    for (name, guest, why) in [
        ("a", "ana", Code::Unreachable),
        ("d", "di", Code::BadContent),
    ] {
        let ask = change("ana", name, "daily", &daily.version, later(&["bo", guest]));
        assert_eq!(code(home.it.change(&dot("di"), ask).await), why);
    }
    let ask = change("ana", "later", "daily", &daily.version, later(&["bo"]));
    let now = home
        .it
        .change(&dot("di"), ask)
        .await
        .unwrap()
        .event
        .unwrap();
    assert!(now.change);
    assert_eq!((now.organiser, now.id), (dot("di"), id("later")));
    let on = home.on("bo", None, 14, 15).await;
    assert_eq!(said(&on), ["daily 321", "later 347"]);

    // It reads so from the logs alone, and is over when Di says so.
    let ask = cancel("ana", "off", "later", &id("later"), Which::All {});
    home.another().cancel(&dot("di"), ask).await.unwrap();
    assert!(home.on("bo", None, 15, 16).await.is_empty());
}

#[tokio::test]
async fn what_was_taken_over_is_handed_on() {
    let home = left().await;
    // Bo was invited, and organises it now.
    assert_eq!(
        home.hand_over("h", "ana", "bo").await.unwrap(),
        held(2, 0, 0)
    );
    let daily = home.get("bo", "ana", "daily").await.unwrap();
    assert!(daily.change);
    assert_eq!(daily.event.guests, [dot("cy")]);
    let brief = home.on("bo", None, 11, 11).await.remove(0).what.unwrap();
    assert_eq!((brief.invited, brief.answer), (false, None));
    // Nobody takes over from one who is there.
    let from_bo = home.hand_over("x", "bo", "di").await;
    assert_eq!(code(from_bo), Code::NotAllowed);

    // Ana is back, and it is not hers to see or to change.
    home.go(&["bo"], true);
    // To take over from oneself, or as one who is not there, is nothing.
    let from_bo = home.hand_over("x", "bo", "bo").await;
    assert_eq!(code(from_bo), Code::BadRequest);
    let from_bo = home.hand_over("x", "bo", "nobody").await;
    assert_eq!(code(from_bo), Code::Unreachable);
    assert_eq!(said(&home.on("ana", None, 9, 11).await), ["past 206"]);
    assert_eq!(code(home.get("ana", "ana", "daily").await), Code::NotFound);
    assert!(home.get("cy", "ana", "daily").await.unwrap().left);
    // Only what others are invited to goes on: of `last` none are left.
    assert_eq!(
        home.hand_over("i", "bo", "ana").await.unwrap(),
        held(1, 0, 0)
    );
    assert_eq!(said(&home.on("ana", None, 11, 11).await), ["daily 249"]);
    let daily = home.get("ana", "ana", "daily").await.unwrap();
    assert_eq!((daily.change, daily.organiser), (true, dot("ana")));
}

/// A calendar of Ana's that Cy and everyone write on, with something on it
/// that Bo is invited to and something that nobody is, and Ana is gone.
async fn team(managers: &[&str]) -> (Home, CalendarId) {
    let home = Home::new();
    let make = Make {
        id: id("m"),
        name: "Team".into(),
    };
    let team = home.it.make(&dot("ana"), make).await.unwrap().id;
    home.share("ana", &team, With::Everyone {}, Some(Level::Write))
        .await;
    for manager in managers {
        let with = With::Dot { dot: dot(manager) };
        home.share("ana", &team, with, Some(Level::Manage)).await;
    }
    for (name, guests) in [("meet", &["bo"][..]), ("alone", &[])] {
        let ask = add(&team, name, event(what(name, 12, 9, 10), guests));
        home.it.add(&dot("cy"), ask).await.unwrap();
    }
    home.go(&["ana"], true);
    (home, team)
}

#[tokio::test]
async fn a_calendar_goes_on_with_all_that_is_on_it() {
    let (home, team) = team(&["di"]).await;
    // It is there for nobody, but what is on it for who is invited.
    assert!(home.on("cy", None, 12, 12).await.is_empty());
    assert_eq!(said(&home.on("bo", None, 12, 12).await), ["meet 273"]);
    let cy = home.it.updates(&dot("cy"), None).await.unwrap().after;
    let di = home.it.updates(&dot("di"), None).await.unwrap().after;
    assert_eq!(home.held("ana").await, held(0, 0, 1));
    let given = home.hand_over("h", "ana", "di").await.unwrap();
    assert_eq!(
        (given, home.held("ana").await),
        (held(0, 0, 1), held(0, 0, 0))
    );
    // Those who follow are told that there is another calendar.
    for (who, after) in [("cy", cy), ("di", di)] {
        let (calendars, list, _) = home.told(who, &after).await;
        assert!(list && calendars.contains(&team), "{who}");
    }
    let look = async |by: &str| {
        let ask = Look {
            calendar: team.clone(),
        };
        home.it.look(&dot(by), ask).await
    };
    let view = look("di").await.unwrap();
    assert_eq!((view.owner, view.level), (dot("di"), Level::Manage));
    assert!(view.shared.unwrap().dots.is_empty());
    let mut on = said(&home.on("cy", None, 12, 12).await);
    on.sort();
    assert_eq!(on, ["alone 273", "meet 273"]);
    let meet = home.it.get(&dot("bo"), get(&team, "meet", None)).await;
    let meet = meet.unwrap();
    assert_eq!((meet.organiser, meet.left), (dot("di"), false));
    // Ana, back, sees of it what everyone does.
    home.go(&[], true);
    let view = look("ana").await.unwrap();
    assert_eq!((view.owner, view.level), (dot("di"), Level::Write));
    // It is Di's to delete, and to be passed on; another server reads it so.
    home.go(&["di"], true);
    assert_eq!(
        home.hand_over("i", "di", "cy").await.unwrap(),
        held(0, 0, 1)
    );
    let gone = Delete {
        calendar: team.clone(),
        id: id("gone"),
    };
    home.another().delete(&dot("cy"), gone).await.unwrap();
    assert!(home.on("bo", None, 12, 12).await.is_empty());
}

#[tokio::test]
async fn nobody_comes_by_a_calendar_to_be_with_whom_they_may_not() {
    let (home, _) = team(&[]).await;
    for (a, b) in [("di", "bo"), ("di", "cy")] {
        home.meet();
        home.part(a, b);
        let di = home.hand_over("h", "ana", "di").await;
        assert_eq!(code(di), Code::Unreachable, "{b} is on it");
    }
    home.meet();
    let ana = home.hand_over("h", "bo", "ana").await;
    assert_eq!(code(ana), Code::NotAllowed);
}

#[tokio::test]
async fn what_someone_left_is_cleared_away() {
    let home = left().await;
    let secret = |name: &str, guests: &[&str]| {
        let mut event = event(what(name, 12, 1, 2), guests);
        event.what.private = true;
        event
    };
    home.go(&[], true);
    home.add("ana", "talk", secret("talk", &["bo"])).await;
    home.add("ana", "diary", secret("diary", &[])).await;
    assert_eq!(code(home.clear("x", "ana", false).await), Code::NotAllowed);
    home.go(&["ana"], true);
    assert_eq!(home.held("ana").await, held(3, 1, 0));

    // What is private, alone; then the rest. What is over stays.
    let bo = home.it.updates(&dot("bo"), None).await.unwrap().after;
    assert_eq!(home.clear("a", "ana", true).await.unwrap(), held(1, 1, 0));
    assert_eq!(home.told("bo", &bo).await.0, [own("bo")]);
    assert_eq!(code(home.get("bo", "ana", "talk").await), Code::NotFound);
    assert_eq!(home.held("ana").await, held(2, 0, 0));
    assert_eq!(home.clear("b", "ana", true).await.unwrap(), held(0, 0, 0));
    assert_eq!(home.clear("c", "ana", false).await.unwrap(), held(2, 0, 0));
    assert_eq!(home.held("ana").await, held(0, 0, 0));
    assert_eq!(said(&home.on("bo", None, 9, 20).await), ["past 206"]);
    home.go(&[], true);
    assert_eq!(said(&home.on("ana", None, 9, 20).await), ["past 206"]);
}

#[tokio::test]
async fn what_was_taken_over_is_cleared_away_too() {
    let home = left().await;
    home.hand_over("h", "ana", "di").await.unwrap();
    home.go(&["ana", "di"], true);
    assert_eq!(home.clear("c", "di", false).await.unwrap(), held(2, 0, 0));
    assert_eq!(said(&home.on("bo", None, 9, 20).await), ["past 206"]);
}

#[tokio::test]
async fn a_calendar_that_someone_else_manages_is_not_cleared_away() {
    // Bo may not be with Cy, who wrote on it, so it is Di's.
    let (home, team) = team(&["bo", "di"]).await;
    home.part("bo", "cy");
    assert_eq!(home.clear("x", "ana", true).await.unwrap(), held(0, 0, 0));
    assert_eq!(home.clear("c", "ana", false).await.unwrap(), held(0, 0, 1));
    let ask = Look { calendar: team };
    let view = home.it.look(&dot("di"), ask).await.unwrap();
    assert_eq!(view.owner, dot("di"));
}

#[tokio::test]
async fn a_calendar_that_nobody_else_manages_is_cleared_away() {
    let (home, team) = team(&[]).await;
    assert_eq!(home.clear("c", "ana", false).await.unwrap(), held(0, 0, 1));
    assert_eq!(home.held("ana").await, held(0, 0, 0));
    assert!(home.on("bo", None, 12, 12).await.is_empty());
    home.go(&[], true);
    for who in ["ana", "cy"] {
        let ask = Look {
            calendar: team.clone(),
        };
        assert_eq!(code(home.it.look(&dot(who), ask).await), Code::NotFound);
    }
}
