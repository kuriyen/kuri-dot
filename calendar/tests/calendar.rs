//! A calendar's rules, through what its log makes of it.

use jiff::civil::{Date, date};
use jiff::tz::TimeZoneDatabase;
use kuri_dot_calendar::calendar::{MAX_ONCE, MAX_SHARED};
use kuri_dot_calendar::entry::{MAX_GUESTS, MAX_TITLE};
use kuri_dot_calendar::{
    Calendar, Code, Days, Dot, Entry, Event, Every, Fact, Fault, Id, Kept, Level, Repeat, Reply,
    Sight, Until, What, When, With, Zones,
};

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

/// On a day of June 2027, from one hour to another in Shanghai.
fn what(title: &str, day: i8, from: i8, to: i8) -> What {
    let at = |hour| date(2027, 6, day).at(hour, 0, 0, 0);
    What {
        title: title.into(),
        when: When::Timed {
            start: at(from),
            end: at(to),
            zone: "Asia/Shanghai".into(),
        },
        place: String::new(),
        notes: String::new(),
        private: false,
        free: false,
        remind: vec![],
    }
}

fn once(title: &str, guests: &[&str]) -> Event {
    Event {
        what: what(title, 1, 9, 10),
        repeat: None,
        guests: guests.iter().map(|g| dot(g)).collect(),
    }
}

fn daily(title: &str, guests: &[&str]) -> Event {
    Event {
        repeat: Some(Repeat {
            every: Every::Day {},
            interval: 1,
            until: None,
        }),
        ..once(title, guests)
    }
}

fn june(day: i8) -> Date {
    date(2027, 6, day)
}

fn days(first: i8, last: i8) -> Days {
    Days::new(&Zones::default(), june(first), june(last), "Asia/Shanghai").unwrap()
}

/// A log and what it folds to, written to as a server does: checked, then
/// appended, then folded.
struct Log {
    entries: Vec<Entry>,
    folded: Calendar,
}

fn entry(name: &str, by: &str, at: u64, fact: Fact) -> Entry {
    Entry {
        id: id(name),
        by: dot(by),
        at,
        fact,
    }
}

impl Log {
    fn begin(fact: Fact) -> Log {
        let first = entry("begin", "ana", 1, fact);
        Log {
            folded: Calendar::begin(1, &first).unwrap(),
            entries: vec![first],
        }
    }

    fn own() -> Log {
        Log::begin(Fact::Own {})
    }

    fn made() -> Log {
        Log::begin(Fact::Made {
            name: "Home".into(),
        })
    }

    /// Appends without asking first, as a writer does that was overtaken.
    fn append(&mut self, name: &str, by: &str, fact: Fact) -> Result<(), Fault> {
        let number = self.entries.len() as u64 + 1;
        let entry = entry(name, by, number, fact);
        let before = self.folded.clone();
        let checked = self.folded.check(&entry);
        let applied = self.folded.apply(number, &entry);
        assert_eq!(checked, applied, "check and apply agree");
        if applied.is_err() {
            assert!(self.folded.events().eq(before.events()), "nothing changed");
        }
        self.entries.push(entry);
        applied
    }

    fn ok(&mut self, name: &str, by: &str, fact: Fact) {
        self.append(name, by, fact).unwrap();
    }

    fn refused(&mut self, name: &str, by: &str, fact: Fact) -> Code {
        self.append(name, by, fact).unwrap_err().code
    }

    fn add(&mut self, name: &str, event: Event) {
        self.ok(name, "ana", Fact::Added { event });
    }

    fn share(&mut self, with: &str, level: Option<Level>) {
        let with = With::Dot { dot: dot(with) };
        let name = format!("share{}", self.entries.len());
        self.ok(&name, "ana", Fact::Shared { with, level });
    }

    fn event(&self, name: &str) -> &Kept {
        let found = self.folded.events().find(|kept| kept.id == id(name));
        found.unwrap_or_else(|| panic!("no {name}"))
    }

    fn version(&self, name: &str) -> Id {
        self.event(name).version.clone()
    }

    /// Changes the event as one who has seen its last version.
    fn change(&mut self, name: &str, by: &str, event: &str, now: Event) -> Result<(), Fault> {
        let seen = self.version(event);
        let event = id(event);
        self.append(name, by, Fact::Changed { event, seen, now })
    }

    fn change_once(&mut self, name: &str, by: &str, event: &str, on: Date, now: Option<What>) {
        let seen = self.version(event);
        let event = id(event);
        self.ok(
            name,
            by,
            Fact::Once {
                event,
                seen,
                on,
                now,
            },
        );
    }

    fn answer(
        &mut self,
        name: &str,
        by: &str,
        seen: &str,
        on: Option<Date>,
        answer: Reply,
    ) -> Result<(), Fault> {
        self.append(name, by, answered("e", seen, on, answer))
    }

    /// The titles on those days with the hour each begins at, in order.
    fn on(&self, first: i8, last: i8) -> Vec<String> {
        let days = days(first, last);
        let mut times: Vec<_> = self.folded.events().flat_map(|e| e.times(&days)).collect();
        times.sort_by_key(|time| time.span.start);
        let said = |t: &kuri_dot_calendar::Time| {
            let When::Timed { start, .. } = &t.span.when else {
                panic!("a whole day")
            };
            format!("{} {}/{}", t.what.title, start.day(), start.hour())
        };
        times.iter().map(said).collect()
    }

    fn sight(&self, by: &str, event: &str) -> Option<Sight> {
        let kept = self.event(event);
        self.folded.sight(&dot(by), true, kept, &kept.event.what)
    }
}

fn answered(event: &str, seen: &str, on: Option<Date>, answer: Reply) -> Fact {
    Fact::Answered {
        event: id(event),
        seen: id(seen),
        on,
        answer,
    }
}

#[test]
fn whoever_reads_the_log_comes_to_the_same() {
    let mut log = Log::own();
    log.add("e", daily("standup", &["bo"]));
    log.change("c1", "ana", "e", daily("sync", &["bo", "cy"]))
        .unwrap();
    log.answer("a1", "bo", "c1", None, Reply::Yes).unwrap();
    log.change_once("o1", "ana", "e", june(3), Some(what("sync", 3, 14, 15)));
    // Refused where it stands, and left out by everyone.
    let late = Fact::Cancelled {
        event: id("e"),
        seen: id("c1"),
    };
    assert_eq!(log.refused("late", "ana", late), Code::Changed);
    let mut again = Calendar::begin(1, &log.entries[0]).unwrap();
    for (n, entry) in log.entries.iter().enumerate().skip(1) {
        let text = serde_json::to_string(entry).unwrap();
        let read: Entry = serde_json::from_str(&text).unwrap();
        assert_eq!(read, *entry);
        let _ = again.apply(n as u64 + 1, &read);
    }
    assert_eq!(again, log.folded);
    let refused = again.written(&id("late")).unwrap().refused.as_ref();
    assert_eq!(refused.unwrap().code, Code::Changed);
}

#[test]
fn of_two_who_change_it_at_once_the_second_is_told() {
    let mut log = Log::own();
    log.share("bo", Some(Level::Write));
    log.add("e", once("lunch", &[]));
    let changed = |title: &str| Fact::Changed {
        event: id("e"),
        seen: id("e"),
        now: once(title, &[]),
    };
    log.ok("c1", "ana", changed("early lunch"));
    assert_eq!(
        log.refused("c2", "bo", changed("late lunch")),
        Code::Changed
    );
    assert_eq!(log.event("e").event.what.title, "early lunch");
    // Having read it again, they can.
    log.change("c3", "bo", "e", once("late lunch", &[]))
        .unwrap();
    assert_eq!(log.event("e").event.what.title, "late lunch");
}

#[test]
fn one_time_is_changed_on_its_own() {
    let mut log = Log::own();
    log.add("e", daily("run", &[]));
    log.change_once("o1", "ana", "e", june(2), Some(what("run", 4, 18, 19)));
    log.change_once("o2", "ana", "e", june(3), None);
    assert_eq!(log.on(1, 5), ["run 1/9", "run 4/9", "run 4/18", "run 5/9"]);
    // It is where it was moved to and not where it was, though only one of
    // the two is asked for.
    assert!(log.on(2, 3).is_empty());
    assert_eq!(log.on(4, 4), ["run 4/9", "run 4/18"]);
    let on = log.event("e").times(&days(4, 4));
    let mut dates: Vec<Date> = on.iter().map(|t| t.span.on).collect();
    dates.sort();
    assert_eq!(
        dates,
        [june(2), june(4)],
        "still named by when it was to be"
    );
    // A time that is not there, or of what does not repeat.
    log.add("single", once("one", &[]));
    for (event, on, code) in [
        ("e", date(2027, 5, 31), Code::NotFound),
        ("single", june(1), Code::BadRequest),
    ] {
        let seen = log.version(event);
        let event = id(event);
        let fact = Fact::Once {
            event,
            seen,
            on,
            now: None,
        };
        let name = format!("no{}", log.entries.len());
        assert_eq!(log.refused(&name, "ana", fact), code);
    }
}

#[test]
fn what_was_not_said_of_one_goes_along_with_all() {
    let mut log = Log::own();
    log.add("e", daily("run", &[]));
    log.change_once("o1", "ana", "e", june(2), Some(what("run", 2, 18, 19)));
    log.change_once("o2", "ana", "e", june(3), Some(what("race", 3, 9, 10)));
    log.change_once("o3", "ana", "e", june(4), None);
    let mut now = daily("jog", &[]);
    now.what = what("jog", 1, 7, 8);
    log.change("c", "ana", "e", now).unwrap();
    assert_eq!(log.on(1, 5), ["jog 1/7", "jog 2/18", "race 3/7", "jog 5/7"]);
    // Every other day, the second and the fourth are no more.
    let mut now = daily("jog", &[]);
    now.what = what("jog", 1, 7, 8);
    now.repeat.as_mut().unwrap().interval = 2;
    log.change("c2", "ana", "e", now).unwrap();
    assert_eq!(log.on(1, 5), ["jog 1/7", "race 3/7", "jog 5/7"]);
    // Nothing is kept for them to come back with.
    assert_eq!(log.event("e").once.len(), 1);
}

#[test]
fn from_one_time_on_it_is_another() {
    let mut log = Log::own();
    log.add("e", daily("run", &["bo"]));
    log.answer("a1", "bo", "e", None, Reply::Yes).unwrap();
    log.change_once("o1", "ana", "e", june(2), Some(what("walk", 2, 9, 10)));
    log.change_once("o2", "ana", "e", june(5), Some(what("race", 5, 9, 10)));
    let mut now = daily("swim", &["bo"]);
    now.what = what("swim", 4, 12, 13);
    let split = |on, now: &Event| Fact::Split {
        event: id("e"),
        seen: id("o2"),
        on,
        now: Some(now.clone()),
    };
    assert_eq!(
        log.refused("no", "ana", split(june(1), &now)),
        Code::BadRequest
    );
    log.ok("later", "ana", split(june(4), &now));
    assert_eq!(
        log.on(1, 5),
        ["run 1/9", "walk 2/9", "run 3/9", "swim 4/12", "swim 5/12"]
    );
    let first = log.event("e");
    let until = first.event.repeat.as_ref().unwrap().until;
    assert_eq!(until, Some(Until::Date { last: june(3) }));
    assert_eq!(first.answer(&dot("bo"), None), Some(Reply::Yes));
    assert_eq!(log.event("later").answer(&dot("bo"), None), None);
    // Both can be changed from here.
    log.change("c1", "ana", "e", daily("run", &[])).unwrap();
    log.change("c2", "ana", "later", daily("swim", &[]))
        .unwrap();
}

#[test]
fn whoever_is_invited_answers_for_themselves() {
    let mut log = Log::own();
    log.add("e", daily("plan", &["bo", "cy"]));
    log.answer("a1", "bo", "e", None, Reply::Yes).unwrap();
    log.answer("a2", "bo", "e", Some(june(3)), Reply::No)
        .unwrap();
    let bo = |log: &Log, day| log.event("e").answer(&dot("bo"), Some(june(day)));
    assert_eq!(
        (bo(&log, 2), bo(&log, 3)),
        (Some(Reply::Yes), Some(Reply::No))
    );
    assert_eq!(log.event("e").answer(&dot("cy"), None), None);
    // An answer is no change: whoever was about to change it still may.
    assert_eq!(log.version("e"), id("e"));
    // Who is not invited sees nothing, and who only sees it does not answer.
    log.share("eve", Some(Level::Read));
    let yes = || answered("e", "e", None, Reply::Yes);
    assert_eq!(log.refused("a3", "eve", yes()), Code::NotAllowed);
    log.ok(
        "hide",
        "ana",
        Fact::Shared {
            with: With::Everyone {},
            level: None,
        },
    );
    assert_eq!(log.refused("a4", "dan", yes()), Code::NotFound);
    let never = answered("e", "e", Some(date(2027, 5, 1)), Reply::Yes);
    assert_eq!(log.refused("a5", "bo", never), Code::NotFound);
    // For all, it is for those too that they had answered on their own.
    log.answer("a6", "bo", "e", None, Reply::Maybe).unwrap();
    assert_eq!(bo(&log, 3), Some(Reply::Maybe));
}

#[test]
fn an_answer_is_to_when_it_was() {
    let mut log = Log::own();
    log.share("bo", Some(Level::Write));
    log.add("e", daily("plan", &["bo", "cy"]));
    for by in ["bo", "cy"] {
        log.answer(&format!("a-{by}"), by, "e", None, Reply::Yes)
            .unwrap();
    }
    let said = |log: &Log, by: &str, day| log.event("e").answer(&dot(by), Some(june(day)));
    // Other words are no other time.
    log.change("c1", "ana", "e", daily("plan it", &["bo", "cy"]))
        .unwrap();
    assert_eq!(said(&log, "cy", 1), Some(Reply::Yes));
    // One is moved: for that one they are asked again, but for who moved it.
    log.change_once("o1", "bo", "e", june(2), Some(what("plan it", 2, 15, 16)));
    assert_eq!(said(&log, "bo", 2), Some(Reply::Yes));
    assert_eq!(
        (said(&log, "cy", 1), said(&log, "cy", 2)),
        (Some(Reply::Yes), None)
    );
    // Cy says yes before hearing of it: to the others, and not to that one.
    log.answer("a1", "cy", "c1", None, Reply::Maybe).unwrap();
    assert_eq!(
        (said(&log, "cy", 1), said(&log, "cy", 2)),
        (Some(Reply::Maybe), None)
    );
    let on = Some(june(2));
    let early = log.answer("a2", "cy", "c1", on, Reply::Yes);
    assert_eq!(early.unwrap_err().code, Code::Changed);
    log.answer("a3", "cy", "o1", on, Reply::No).unwrap();
    assert_eq!(said(&log, "cy", 2), Some(Reply::No));
    // All of it is moved: whatever was answered is no answer any more.
    let mut now = daily("plan it", &["bo", "cy"]);
    now.what = what("plan it", 1, 11, 12);
    log.change("c2", "ana", "e", now).unwrap();
    for by in ["bo", "cy"] {
        assert_eq!((said(&log, by, 1), said(&log, by, 2)), (None, None));
    }
    let early = log.answer("a4", "cy", "o1", None, Reply::Yes);
    assert_eq!(early.unwrap_err().code, Code::Changed);
    log.answer("a5", "cy", "c2", None, Reply::Yes).unwrap();
    // Invited again, they are asked again.
    let seen = log.version("e");
    assert_eq!(seen, id("c2"));
    let mut without = log.event("e").event.clone();
    without.guests = vec![dot("bo")];
    let with = log.event("e").event.clone();
    log.change("c3", "ana", "e", without).unwrap();
    log.change("c4", "ana", "e", with).unwrap();
    assert_eq!(said(&log, "cy", 1), None);
}

#[test]
fn each_sees_what_is_shared_with_them() {
    let mut log = Log::own();
    log.share("reads", Some(Level::Read));
    log.share("writes", Some(Level::Write));
    let mut private = once("doctor", &["guest"]);
    private.what.private = true;
    let mut free = once("birthday", &[]);
    free.what.free = true;
    log.add("open", once("lunch", &[]));
    log.add("private", private);
    log.add("free", free);
    let sees = |log: &Log, by: &str| ["open", "private", "free"].map(|e| log.sight(by, e));
    let (all, busy) = (Some(Sight::All), Some(Sight::Busy));
    assert_eq!(sees(&log, "ana"), [all, all, all]);
    assert_eq!(sees(&log, "writes"), [all, all, all]);
    assert_eq!(sees(&log, "reads"), [all, busy, all]);
    assert_eq!(sees(&log, "guest"), [busy, all, None]);
    // Anyone the owner can reach knows when they are busy, and no one else.
    assert_eq!(sees(&log, "dan"), [busy, busy, None]);
    let open = log.event("open");
    assert_eq!(
        log.folded.sight(&dot("dan"), false, open, &open.event.what),
        None
    );
    // Unless the owner says otherwise.
    log.ok(
        "hide",
        "ana",
        Fact::Shared {
            with: With::Everyone {},
            level: None,
        },
    );
    assert_eq!(sees(&log, "dan"), [None, None, None]);
    assert_eq!(sees(&log, "guest"), [None, all, None]);
    // No longer invited, they see none of it.
    log.change("c", "ana", "private", once("doctor", &[]))
        .unwrap();
    assert_eq!(sees(&log, "guest"), [None, None, None]);
    // One made to be shared shows nobody anything until it is.
    let mut made = Log::made();
    made.add("e", once("lunch", &[]));
    assert_eq!(made.sight("dan", "e"), None);
}

#[test]
fn each_does_what_is_shared_with_them() {
    let mut log = Log::made();
    let levels = [Level::Busy, Level::Read, Level::Write, Level::Manage];
    for (name, level) in ["busy", "reads", "writes", "manages"].iter().zip(levels) {
        log.share(name, Some(level));
    }
    log.add("e", once("lunch", &["guest"]));
    let facts = || {
        let (event, seen) = (id("e"), id("e"));
        [
            Fact::Added {
                event: once("tea", &[]),
            },
            Fact::Changed {
                event,
                seen,
                now: once("dinner", &["guest"]),
            },
            Fact::Named {
                name: "House".into(),
            },
            Fact::Deleted {},
        ]
    };
    let ask = |log: &Log, by: &str| {
        facts().map(|fact| {
            let asked = log.folded.check(&entry("new", by, 9, fact));
            asked.err().map(|fault| fault.code)
        })
    };
    let (no, none) = (Some(Code::NotAllowed), Some(Code::NotFound));
    assert_eq!(ask(&log, "ana"), [None, None, None, None]);
    assert_eq!(ask(&log, "manages"), [None, None, None, no]);
    assert_eq!(ask(&log, "writes"), [None, None, no, no]);
    assert_eq!(ask(&log, "reads"), [no, no, no, no]);
    assert_eq!(ask(&log, "busy"), [no, none, no, no]);
    assert_eq!(ask(&log, "guest"), [none, no, none, none]);
    assert_eq!(ask(&log, "dan"), [none, none, none, none]);
    // Taken back, it is as it was before.
    log.share("writes", None);
    assert_eq!(ask(&log, "writes"), [none, none, none, none]);
    // Its owner stays its owner, and not everyone can be made another.
    let with = With::Dot { dot: dot("ana") };
    let fact = Fact::Shared {
        with,
        level: Some(Level::Busy),
    };
    assert_eq!(log.refused("s1", "manages", fact), Code::BadRequest);
    let with = With::Everyone {};
    let fact = Fact::Shared {
        with,
        level: Some(Level::Manage),
    };
    assert_eq!(log.refused("s2", "ana", fact), Code::BadRequest);
}

#[test]
fn a_calendar_that_is_deleted_is_not_found() {
    let mut log = Log::made();
    log.share("bo", Some(Level::Manage));
    log.add("e", once("lunch", &["cy"]));
    log.ok("delete", "ana", Fact::Deleted {});
    assert!(log.folded.deleted() && log.folded.events().next().is_none());
    assert_eq!(log.folded.level(&dot("ana"), true), None);
    let added = Fact::Added {
        event: once("tea", &[]),
    };
    assert_eq!(log.refused("e2", "ana", added), Code::NotFound);
    // One's own stays, and has no name.
    let mut own = Log::own();
    assert_eq!(own.refused("d", "ana", Fact::Deleted {}), Code::BadRequest);
    let named = Fact::Named {
        name: "Mine".into(),
    };
    assert_eq!(own.refused("n", "ana", named), Code::BadRequest);
}

#[test]
fn what_is_cancelled_is_not_there() {
    let mut log = Log::own();
    log.add("e", once("lunch", &["bo"]));
    let cancelled = || Fact::Cancelled {
        event: id("e"),
        seen: id("e"),
    };
    assert_eq!(log.refused("x1", "bo", cancelled()), Code::NotAllowed);
    log.ok("x2", "ana", cancelled());
    assert!(log.on(1, 30).is_empty());
    assert_eq!(log.refused("x3", "ana", cancelled()), Code::NotFound);
    let yes = answered("e", "e", None, Reply::Yes);
    assert_eq!(log.refused("a", "bo", yes), Code::NotFound);
    // Its id is not another's.
    let again = Fact::Added {
        event: once("lunch", &[]),
    };
    let number = log.entries.len() as u64 + 1;
    let asked = log.folded.check(&entry("e", "ana", number, again));
    assert_eq!(asked.unwrap_err().code, Code::Conflict);
}

#[test]
fn what_breaks_a_rule_is_refused() {
    let log = Log::own();
    let refused = |event: Event| {
        let asked = log
            .folded
            .check(&entry("e", "ana", 2, Fact::Added { event }));
        asked.unwrap_err().code
    };
    assert_eq!(refused(once("a\nb", &[])), Code::BadContent);
    assert_eq!(
        refused(once(&"x".repeat(MAX_TITLE + 1), &[])),
        Code::BadContent
    );
    assert_eq!(refused(once("x", &["bo", "bo"])), Code::BadContent);
    assert_eq!(refused(once("x", &["ana"])), Code::BadContent);
    let mut crowd = once("x", &[]);
    crowd.guests = (0..=MAX_GUESTS).map(|n| dot(&format!("g{n}"))).collect();
    assert_eq!(refused(crowd), Code::TooManyGuests);
    let mut backwards = once("x", &[]);
    backwards.what = what("x", 1, 10, 9);
    assert_eq!(refused(backwards), Code::BadTime);
    let mut never = daily("x", &[]);
    never.repeat.as_mut().unwrap().interval = 0;
    assert_eq!(refused(never), Code::BadTime);
    let mut nagging = once("x", &[]);
    nagging.what.remind = vec![1, 2, 3, 4, 5, 6];
    assert_eq!(refused(nagging), Code::BadContent);
    // What a log begins with, and nothing else.
    let first = entry("begin", "ana", 1, Fact::Made { name: " ".into() });
    assert_eq!(
        Calendar::begin(1, &first).unwrap_err().code,
        Code::BadContent
    );
    let first = entry("begin", "ana", 1, Fact::Deleted {});
    assert_eq!(Calendar::begin(1, &first).unwrap_err().code, Code::NotFound);
}

#[test]
fn there_are_only_so_many() {
    let mut log = Log::own();
    log.add("e", daily("run", &[]));
    for n in 0..MAX_ONCE {
        let on = june(1).checked_add(jiff::ToSpan::days(n as i32)).unwrap();
        log.change_once(&format!("o{n}"), "ana", "e", on, None);
    }
    let on = june(1)
        .checked_add(jiff::ToSpan::days(MAX_ONCE as i32))
        .unwrap();
    let one = |on| Fact::Once {
        event: id("e"),
        seen: id(&format!("o{}", MAX_ONCE - 1)),
        on,
        now: None,
    };
    assert_eq!(log.refused("more", "ana", one(on)), Code::BadRequest);
    // One of those can still be changed again.
    log.ok("again", "ana", one(june(1)));
    for n in 0..MAX_SHARED {
        log.share(&format!("d{n}"), Some(Level::Read));
    }
    let shared = |with: &str| Fact::Shared {
        with: With::Dot { dot: dot(with) },
        level: Some(Level::Write),
    };
    assert_eq!(log.refused("s", "ana", shared("more")), Code::BadRequest);
    log.ok("s2", "ana", shared("d0"));
}

#[test]
fn newer_rules_of_a_zone_change_the_instants_and_not_the_log() {
    let mut log = Log::own();
    log.add("e", daily("run", &["bo"]));
    log.change_once("o", "ana", "e", june(2), Some(what("run", 2, 18, 19)));
    // The same zone after its country has moved an hour ahead for good.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("Asia")).unwrap();
    let (_, tokyo) = jiff_tzdb::get("Asia/Tokyo").unwrap();
    std::fs::write(dir.path().join("Asia/Shanghai"), tokyo).unwrap();
    let newer = Zones::new(TimeZoneDatabase::from_dir(dir.path()).unwrap());
    let starts = |zones: &Zones| -> Vec<String> {
        let days = Days::new(zones, june(1), june(2), "Asia/Shanghai").unwrap();
        let times = log.event("e").times(&days);
        let start = |t: &kuri_dot_calendar::Time| t.span.start.to_string();
        times.iter().map(start).collect()
    };
    assert_eq!(
        starts(&Zones::default()),
        ["2027-06-01T01:00:00Z", "2027-06-02T10:00:00Z"]
    );
    assert_eq!(
        starts(&newer),
        ["2027-06-01T00:00:00Z", "2027-06-02T09:00:00Z"]
    );
    // No entry has an instant in it, but for when it was written.
    for entry in &log.entries {
        let fact = serde_json::to_string(&entry.fact).unwrap();
        assert!(!fact.contains('Z') && !fact.contains("+08"), "{fact}");
    }
    // Where the zone is not known at all, the event is taken to be where
    // whoever looks is, and is said to be; the rest is as it was.
    let (known, unknown) = ("Asia/Tokyo", "Asia/Shanghai");
    std::fs::rename(dir.path().join(unknown), dir.path().join(known)).unwrap();
    let without = Zones::new(TimeZoneDatabase::from_dir(dir.path()).unwrap());
    let days = Days::new(&without, june(1), june(2), known).unwrap();
    let times = log.event("e").times(&days);
    let starts: Vec<String> = times.iter().map(|t| t.span.start.to_string()).collect();
    assert_eq!(starts, ["2027-06-01T00:00:00Z", "2027-06-02T09:00:00Z"]);
    assert!(times.iter().all(|t| t.span.guess));
}

#[test]
fn what_is_over_by_the_day_is_not_handed_over() {
    let until = |until: Until| {
        let mut event = daily("e", &["bo"]);
        event.repeat.as_mut().unwrap().until = Some(until);
        event
    };
    let days = |first, last| {
        let (first, last) = (june(first), june(last));
        let mut event = once("e", &["bo"]);
        event.what.when = When::Days { first, last };
        event
    };
    for (event, goes) in [
        (once("e", &["bo"]), false),
        (daily("e", &["bo"]), true),
        (until(Until::Count { times: 9 }), false),
        (until(Until::Count { times: 10 }), true),
        (until(Until::Date { last: june(9) }), false),
        (until(Until::Date { last: june(10) }), true),
        (days(8, 9), false),
        (days(8, 10), true),
    ] {
        let first = |fact| Entry {
            id: id("own"),
            by: dot("ana"),
            at: 0,
            fact,
        };
        let mut calendar = Calendar::begin(1, &first(Fact::Own {})).unwrap();
        let text = format!("{event:?}");
        let mut write = |number, name: &str, by: &str, fact| {
            let entry = Entry {
                id: id(name),
                by: dot(by),
                ..first(fact)
            };
            calendar.apply(number, &entry).unwrap();
        };
        write(2, "e", "ana", Fact::Added { event });
        let (from, to, on) = (dot("ana"), dot("di"), june(10));
        write(3, "h", "di", Fact::HandedOver { from, to, on });
        assert_eq!(calendar.events().count(), usize::from(!goes), "{text}");
    }
}

#[test]
fn what_the_host_says_of_who_is_gone_is_of_one_kind_of_calendar() {
    let (ana, di, on) = (dot("ana"), dot("di"), june(10));
    let passed = |from: &Dot, to: &Dot| Fact::Passed {
        from: from.clone(),
        to: to.clone(),
    };
    let cleared = Fact::Cleared {
        from: ana.clone(),
        on,
        private: false,
    };
    let handed = Fact::HandedOver {
        from: ana.clone(),
        to: di.clone(),
        on,
    };
    let own = Fact::Own {};
    let made = Fact::Made {
        name: "Team".into(),
    };
    for (first, by, fact, why) in [
        (&own, "di", passed(&ana, &di), Some(Code::BadRequest)),
        (&own, "di", handed.clone(), None),
        (&own, "ana", cleared.clone(), None),
        (&own, "di", cleared.clone(), Some(Code::BadRequest)),
        (&made, "di", handed, Some(Code::BadRequest)),
        (&made, "ana", cleared, Some(Code::BadRequest)),
        (&made, "di", passed(&ana, &di), None),
        (&made, "bo", passed(&ana, &di), Some(Code::BadRequest)),
        (&made, "ana", passed(&ana, &ana), Some(Code::BadRequest)),
        (&made, "di", passed(&dot("bo"), &di), Some(Code::Changed)),
    ] {
        let entry = |name: &str, by: &str, fact: &Fact| Entry {
            id: id(name),
            by: dot(by),
            at: 0,
            fact: fact.clone(),
        };
        let calendar = Calendar::begin(1, &entry("first", "ana", first)).unwrap();
        let said = calendar.check(&entry("then", by, &fact));
        assert_eq!(said.err().map(|fault| fault.code), why, "{by}: {fact:?}");
    }
}
