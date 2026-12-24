//! Notes over a store, as a host asks them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use kuri_dot_log::directory::Apart;
use kuri_dot_log::store::{Answer, Memory};
use kuri_dot_note::api::*;
use kuri_dot_note::notes::{MAX_ANSWER, MAX_FIRST, MAX_MADE, MAX_NOTES, MAX_START};
use kuri_dot_note::{
    Code, Directory, Dot, Entry, Fact, Fault, Id, New, NoteId, Notes, Store, To, What,
};

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

/// Everyone may be with everyone, but for the pairs in it, `nobody`, who is
/// not there, and those who are gone, of whom `kid` cannot be told what they
/// were.
#[derive(Default)]
struct House {
    apart: Mutex<Vec<(Dot, Dot)>>,
    gone: Mutex<Vec<Dot>>,
}

impl House {
    fn are_apart(&self, a: &Dot, b: &Dot) -> bool {
        let pairs = self.apart.lock().unwrap();
        pairs
            .iter()
            .any(|(c, d)| (a, b) == (c, d) || (a, b) == (d, c))
    }

    fn is_gone(&self, dot: &Dot) -> bool {
        self.gone.lock().unwrap().contains(dot)
    }
}

impl Directory for House {
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
        Box::pin(async move {
            for dot in new {
                assert!(!there.contains(dot), "{dot} is named twice");
                if dot.as_str() == "nobody" || self.is_gone(dot) {
                    return Ok(Some((dot.clone(), dot.clone())));
                }
                if let Some(other) = there.iter().find(|other| self.are_apart(dot, other)) {
                    return Ok(Some((dot.clone(), other.clone())));
                }
            }
            Ok(None)
        })
    }

    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        let gone = dots.iter().filter(|dot| self.is_gone(dot));
        let gone = gone.cloned().collect();
        Box::pin(async { Ok(gone) })
    }

    fn kept<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        let kept = dots.iter().filter(|dot| match self.is_gone(dot) {
            true => by.as_str() == "kid",
            false => self.are_apart(by, dot),
        });
        let kept = kept.cloned().collect();
        Box::pin(async { Ok(kept) })
    }
}

struct Home {
    store: Arc<Memory>,
    house: Arc<House>,
    clock: Arc<AtomicU64>,
    it: Notes,
}

fn notes(store: &Arc<Memory>, house: &Arc<House>, clock: &Arc<AtomicU64>) -> Notes {
    let clock = clock.clone();
    let clock = move || clock.fetch_add(1, Ordering::SeqCst);
    Notes::new(store.clone(), house.clone(), clock)
}

impl Home {
    fn new() -> Home {
        let (store, house) = Default::default();
        let clock = Arc::new(AtomicU64::new(1));
        Home {
            it: notes(&store, &house, &clock),
            store,
            house,
            clock,
        }
    }

    /// Another server over the same store, as after a restart or beside it.
    fn another(&self) -> Notes {
        notes(&self.store, &self.house, &self.clock)
    }

    fn part(&self, a: &str, b: &str) {
        self.house.apart.lock().unwrap().push((dot(a), dot(b)));
    }

    fn go(&self, who: &str) {
        self.house.gone.lock().unwrap().push(dot(who));
    }

    async fn make(&self, by: &str, name: &str, what: What) -> NoteView {
        let made = self.it.make(&dot(by), make(name, what)).await;
        made.unwrap().note.unwrap()
    }

    async fn share(&self, note: &NoteId, by: &str, with: &str) -> Result<Changed, Fault> {
        let request = Share {
            note: note.clone(),
            id: Id::random(),
            with: dot(with),
        };
        self.it.share(&dot(by), request).await
    }

    async fn write(&self, note: &NoteId, by: &str, text: &str) -> Result<NoteView, Fault> {
        let seen = self.get(note, by).await?;
        let Body::Text { version, .. } = seen.what else {
            panic!("no text")
        };
        let write = Write {
            note: note.clone(),
            id: Id::random(),
            seen: version,
            text: text.into(),
        };
        let changed = self.it.write(&dot(by), write).await?;
        Ok(changed.note.unwrap())
    }

    async fn get(&self, note: &NoteId, by: &str) -> Result<NoteView, Fault> {
        let note = note.clone();
        self.it.get(&dot(by), Get { note }).await
    }

    async fn sees(&self, note: &NoteId, who: &str) -> bool {
        let one = match self.get(note, who).await {
            Ok(_) => true,
            Err(fault) => {
                assert_eq!(fault.code, Code::NotFound, "{fault}");
                false
            }
        };
        let listed = self.titles(who).await;
        assert_eq!(!listed.is_empty(), one, "of one note");
        one
    }

    /// The titles of all `who` has, over as many answers as it takes.
    async fn titles(&self, who: &str) -> Vec<String> {
        let mut titles = Vec::new();
        let mut after = None;
        loop {
            let list = self.it.list(&dot(who), List { after }).await.unwrap();
            assert!(list.notes.len() <= MAX_NOTES);
            titles.extend(list.notes.into_iter().map(|brief| brief.title));
            match list.next {
                Some(next) => after = Some(next),
                None => return titles,
            }
        }
    }

    async fn told(&self, who: &str, after: &Cursor) -> (Vec<NoteId>, bool, Cursor) {
        let updates = self.it.updates(&dot(who), Some(after)).await.unwrap();
        match updates.told {
            None => (vec![], false, updates.after),
            Some(Told::Changed {
                notes,
                list,
                cursor,
            }) => {
                assert_eq!(cursor, updates.after);
                (notes, list, cursor)
            }
            other => panic!("{other:?}"),
        }
    }
}

fn text(text: &str) -> What {
    What::Text { text: text.into() }
}

fn things(items: &[&str]) -> What {
    let new = |name: &&str| New {
        id: id(name),
        text: (*name).into(),
    };
    What::List {
        items: items.iter().map(new).collect(),
    }
}

/// A note called as its request is.
fn make(name: &str, what: What) -> Make {
    Make {
        id: id(name),
        title: name.into(),
        what,
    }
}

fn code<T: std::fmt::Debug>(answer: Result<T, Fault>) -> Code {
    answer.unwrap_err().code
}

#[tokio::test]
async fn a_note_is_seen_by_who_has_it() {
    let home = Home::new();
    let note = home.make("ana", "n", text("x")).await.id;
    assert!(home.sees(&note, "ana").await);
    assert!(!home.sees(&note, "bo").await);

    let shared = home.share(&note, "ana", "bo").await.unwrap();
    let shared = shared.note.unwrap().about.shared;
    assert_eq!(shared, [Shared { dot: dot("bo") }]);
    assert!(home.sees(&note, "bo").await);
    assert!(!home.sees(&note, "cy").await);
    let now = home.write(&note, "bo", "y").await.unwrap();
    assert_eq!((now.about.owner, now.about.by), (dot("ana"), dot("bo")));
    assert_eq!(home.write(&note, "ana", "z").await.unwrap().title, "n");
    assert_eq!(code(home.share(&note, "bo", "cy").await), Code::NotAllowed);
    // Nobody outside learns that it is there.
    assert_eq!(code(home.share(&note, "cy", "cy").await), Code::NotFound);
    let nobody = home.share(&note, "ana", "nobody").await;
    assert_eq!(code(nobody), Code::Unreachable);

    // Whoever leaves is told so, and it is there no more.
    let leave = Unshare {
        note: note.clone(),
        id: id("leave"),
        with: dot("bo"),
    };
    for _ in 0..2 {
        let left = home.it.unshare(&dot("bo"), leave.clone()).await;
        assert_eq!(left.unwrap().note, None);
    }
    assert!(!home.sees(&note, "bo").await);

    let delete = Delete {
        note: note.clone(),
        id: id("delete"),
    };
    let deleted = home.it.delete(&dot("ana"), delete).await.unwrap();
    assert_eq!(deleted.note, None);
    assert!(!home.sees(&note, "ana").await);
}

#[tokio::test]
async fn a_request_sent_again_is_done_once() {
    let home = Home::new();
    let first = home.make("ana", "n", things(&["a", "b"])).await;
    let again = home.another();
    let ana = dot("ana");
    let sent = again.make(&ana, make("n", things(&["a", "b"]))).await;
    assert_eq!(sent.unwrap().note, Some(first.clone()));
    let other = again.make(&dot("ana"), make("n", text("other"))).await;
    assert_eq!(code(other), Code::Conflict);
    // Another's is another note.
    let theirs = home.make("bo", "n", text("other")).await;
    assert_ne!(theirs.id, first.id);

    let add = Add {
        note: first.id.clone(),
        id: id("r1"),
        items: vec![New {
            id: id("c"),
            text: "c".into(),
        }],
        to: To::First {},
    };
    let added = home.it.add(&dot("ana"), add.clone()).await.unwrap();
    assert_eq!(again.add(&dot("ana"), add).await.unwrap(), added);
    let tick = Tick {
        note: first.id.clone(),
        id: id("r1"),
        items: [id("a")].into(),
        done: true,
    };
    let used = home.it.tick(&dot("ana"), tick.clone()).await;
    assert_eq!(code(used), Code::Conflict);
    // To who does not see the note, no id is taken.
    let outside = home.it.tick(&dot("bo"), tick).await;
    assert_eq!(code(outside), Code::NotFound);
}

/// Two servers, neither of which has heard of what the other wrote.
#[tokio::test]
async fn of_two_at_once_the_second_is_told() {
    let home = Home::new();
    let made = home.make("ana", "n", text("x")).await;
    home.share(&made.id, "ana", "bo").await.unwrap();
    let another = home.another();
    another.list(&dot("bo"), List::default()).await.unwrap();
    let write = |request: &str, text: &str| Write {
        note: made.id.clone(),
        id: id(request),
        seen: id("n"),
        text: text.into(),
    };
    home.it
        .write(&dot("ana"), write("w1", "hers"))
        .await
        .unwrap();
    for _ in 0..2 {
        let refused = another.write(&dot("bo"), write("w2", "his")).await;
        assert_eq!(code(refused), Code::Changed);
    }
    let Body::Text { text, version } = home.get(&made.id, "bo").await.unwrap().what else {
        panic!("no text")
    };
    assert_eq!((text.as_str(), version), ("hers", id("w1")));
}

#[tokio::test]
async fn a_list_is_ticked_together() {
    let home = Home::new();
    let note = home.make("ana", "n", things(&["a", "b", "c"])).await.id;
    home.share(&note, "ana", "bo").await.unwrap();
    let another = home.another();
    let tick = |request: &str, item: &str| Tick {
        note: note.clone(),
        id: id(request),
        items: [id(item)].into(),
        done: true,
    };
    let (ana, bo) = (dot("ana"), dot("bo"));
    let (one, two) = tokio::join!(
        home.it.tick(&ana, tick("t1", "a")),
        another.tick(&bo, tick("t2", "b")),
    );
    one.unwrap();
    two.unwrap();
    let Body::List { items } = home.get(&note, "ana").await.unwrap().what else {
        panic!("no list")
    };
    let by: Vec<Option<Dot>> = items
        .into_iter()
        .map(|item| item.done.map(|done| done.by))
        .collect();
    assert_eq!(by, [Some(dot("ana")), Some(dot("bo")), None]);
    let list = home.it.list(&bo, List::default()).await.unwrap();
    let first = vec!["c".to_owned()];
    let (items, done) = (3, 2);
    assert_eq!(list.notes[0].what, Start::List { items, done, first });
}

#[tokio::test]
async fn those_kept_apart_do_not_meet_in_a_note() {
    let home = Home::new();
    home.part("kid", "bot");
    let note = home.make("ana", "n", text("x")).await.id;
    home.share(&note, "ana", "bot").await.unwrap();
    let refused = home.share(&note, "ana", "kid").await;
    assert_eq!(code(refused), Code::Unreachable);

    // Nor when the one is out of it, if they wrote there.
    let out = |request: &str| Unshare {
        note: note.clone(),
        id: id(request),
        with: dot("bot"),
    };
    home.it.unshare(&dot("ana"), out("o1")).await.unwrap();
    home.share(&note, "ana", "kid").await.unwrap();
    let kid = Unshare {
        with: dot("kid"),
        ..out("o2")
    };
    home.it.unshare(&dot("ana"), kid).await.unwrap();
    home.share(&note, "ana", "bot").await.unwrap();
    home.write(&note, "bot", "y").await.unwrap();
    home.it.unshare(&dot("ana"), out("o3")).await.unwrap();
    let refused = home.share(&note, "ana", "kid").await;
    assert_eq!(code(refused), Code::Unreachable);
    // Nor once the bot is no more, and nobody can say what they were.
    home.go("bot");
    let refused = home.share(&note, "ana", "kid").await;
    assert_eq!(code(refused), Code::Unreachable);
    home.share(&note, "ana", "bo").await.unwrap();
}

#[tokio::test]
async fn those_parted_afterwards_do_not_see_it_and_the_others_do() {
    let home = Home::new();
    let note = home.make("ana", "n", text("x")).await.id;
    for who in ["bo", "bot", "cy"] {
        home.share(&note, "ana", who).await.unwrap();
    }
    let all = home.it.updates(&dot("bo"), None).await.unwrap().after;
    home.part("bo", "bot");
    for who in ["bo", "bot"] {
        assert!(!home.sees(&note, who).await);
        let refused = home.write(&note, who, "y").await;
        assert_eq!(code(refused), Code::NotFound);
    }
    home.write(&note, "cy", "z").await.unwrap();
    // They are not told of it either.
    assert_eq!(home.told("bo", &all).await.0, []);
    assert_eq!(home.told("ana", &all).await.0, vec![note.clone()]);

    // Once one of them is out of it, and wrote nothing there, the other is.
    let out = Unshare {
        note: note.clone(),
        id: id("o"),
        with: dot("bot"),
    };
    home.it.unshare(&dot("ana"), out).await.unwrap();
    assert!(home.sees(&note, "bo").await);
}

#[tokio::test]
async fn a_note_stays_for_the_others_when_its_owner_is_gone() {
    let home = Home::new();
    let note = home.make("ana", "n", text("x")).await.id;
    for who in ["bo", "kid", "dee"] {
        home.share(&note, "ana", who).await.unwrap();
    }
    home.go("ana");
    home.go("dee");
    // It was theirs to read before, whoever ana was.
    for who in ["bo", "kid"] {
        assert!(home.sees(&note, who).await);
    }
    let now = home.write(&note, "kid", "y").await.unwrap();
    assert!(now.about.left);
    assert_eq!(now.about.owner, dot("ana"));
    let there: Vec<Dot> = now.about.shared.into_iter().map(|one| one.dot).collect();
    assert_eq!(there, [dot("bo"), dot("kid")]);
}

/// The host answers for those it was asked about, and one more has the note by
/// then.
#[tokio::test]
async fn who_joins_while_the_host_is_asked_is_asked_about_too() {
    /// Lets the bot in before it answers for the first time.
    struct Slow {
        home: Home,
        note: NoteId,
        asked: OnceLock<Weak<Notes>>,
    }
    impl Directory for Slow {
        fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
            self.home.house.apart(there, new)
        }

        fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
            Box::pin(async move {
                let entry = Entry {
                    id: id("join"),
                    by: dot("ana"),
                    at: 9,
                    fact: Fact::Shared { with: dot("bot") },
                };
                let entry = serde_json::to_string(&entry).unwrap();
                let log = format!("note/{}", self.note);
                self.home.store.append(&log, "join", &entry).await?;
                // Whoever has no note asks the host nothing, and reads on.
                let notes = self.asked.get().unwrap().upgrade().unwrap();
                notes.list(&dot("dee"), List::default()).await.unwrap();
                self.home.house.gone(dots).await
            })
        }

        fn kept<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
            self.home.house.kept(by, dots)
        }
    }

    let home = Home::new();
    home.part("kid", "bot");
    let note = home.make("ana", "n", text("x")).await.id;
    home.share(&note, "ana", "kid").await.unwrap();
    let store = home.store.clone();
    let slow = Arc::new(Slow {
        home,
        note: note.clone(),
        asked: OnceLock::new(),
    });
    let notes = Arc::new(Notes::new(store, slow.clone(), || 9));
    slow.asked.set(Arc::downgrade(&notes)).unwrap();
    let get = Get { note };
    let refused = notes.get(&dot("kid"), get.clone()).await;
    assert_eq!(code(refused), Code::NotFound);
    let hers = notes.get(&dot("ana"), get).await.unwrap();
    assert_eq!(hers.about.shared.len(), 2);
}

/// Someone who had the note and is gone does not keep anyone from it, unless
/// they wrote in it.
#[tokio::test]
async fn who_is_gone_and_wrote_nothing_is_in_nobodys_way() {
    let home = Home::new();
    let note = home.make("ana", "n", text("x")).await.id;
    home.share(&note, "ana", "bo").await.unwrap();
    home.go("bo");
    home.share(&note, "ana", "kid").await.unwrap();
    assert!(home.sees(&note, "kid").await);
}

#[tokio::test]
async fn the_last_changed_is_first() {
    let home = Home::new();
    let mut ids = Vec::new();
    for n in 0..MAX_NOTES + 3 {
        ids.push(home.make("ana", &format!("n{n}"), text("x")).await.id);
    }
    home.make("bo", "his", text("x")).await;
    // Sharing is no change of what it says.
    home.share(&ids[1], "ana", "bo").await.unwrap();
    home.write(&ids[0], "ana", "y").await.unwrap();
    let titles = home.titles("ana").await;
    assert_eq!(titles.len(), ids.len());
    let last = format!("n{}", MAX_NOTES + 2);
    assert_eq!(titles[..2], ["n0".to_owned(), last]);
    assert_eq!(titles.last().unwrap(), "n1");
    assert_eq!(home.titles("bo").await, ["his", "n1"]);

    for bad in ["", "x", "1", "1/x"] {
        let after = Some(Cursor(bad.into()));
        let refused = home.it.list(&dot("ana"), List { after }).await;
        assert_eq!(code(refused), Code::BadRequest);
    }
}

#[tokio::test]
async fn a_list_tells_how_notes_begin() {
    let home = Home::new();
    home.make("ana", "text", text(&"字".repeat(MAX_START + 1)))
        .await;
    let many: Vec<String> = (0..MAX_FIRST + 1).map(|n| format!("i{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    home.make("ana", "list", things(&many)).await;
    let list = home.it.list(&dot("ana"), List::default()).await.unwrap();
    let Start::List { items, done, first } = &list.notes[0].what else {
        panic!("no list")
    };
    assert_eq!((*items as usize, *done), (many.len(), 0));
    assert_eq!(first, &many[..MAX_FIRST]);
    let Start::Text { start } = &list.notes[1].what else {
        panic!("no text")
    };
    assert_eq!(start, &"字".repeat(MAX_START));
}

/// The largest there can be, with all that comes with the words.
#[tokio::test]
async fn a_whole_note_fits_into_an_answer() {
    use kuri_dot_note::entry::{MAX_ITEMS, MAX_WORDS};
    let home = Home::new();
    let long = |n: usize| id(&format!("{n:064}"));
    let words = MAX_WORDS / MAX_ITEMS;
    let items = (0..MAX_ITEMS).map(|n| New {
        id: long(n),
        text: "x".repeat(words.min(500)),
    });
    let items: Vec<New> = items.collect();
    let who = "d".repeat(128);
    let make = Make {
        id: long(MAX_ITEMS),
        title: String::new(),
        what: What::List {
            items: items.clone(),
        },
    };
    let made = home.it.make(&dot(&who), make).await.unwrap().note.unwrap();
    let tick = Tick {
        note: made.id,
        id: id("t"),
        items: items.into_iter().map(|item| item.id).collect(),
        done: true,
    };
    let all = home.it.tick(&dot(&who), tick).await.unwrap();
    let bytes = serde_json::to_vec(&all).unwrap().len();
    assert!(bytes <= MAX_ANSWER, "{bytes}");
}

#[tokio::test]
async fn whoever_follows_is_told_what_to_read_again() {
    let home = Home::new();
    let bo = dot("bo");
    let start = home.it.updates(&bo, None).await.unwrap();
    assert_eq!(start.told, None);
    let note = home.make("ana", "n", text("x")).await.id;
    // Not bo's, and he is told nothing.
    let (notes, list, after) = home.told("bo", &start.after).await;
    assert_eq!((notes, list), (vec![], false));
    assert_ne!(after, start.after);

    home.share(&note, "ana", "bo").await.unwrap();
    let (notes, list, after) = home.told("bo", &after).await;
    assert_eq!((notes, list), (vec![note.clone()], true));
    home.write(&note, "ana", "y").await.unwrap();
    let (notes, list, after) = home.told("bo", &after).await;
    assert_eq!((notes, list), (vec![note.clone()], false));
    // Someone else who has it now is something to read again as well.
    home.share(&note, "ana", "cy").await.unwrap();
    let (notes, list, after) = home.told("bo", &after).await;
    assert_eq!((notes, list), (vec![note.clone()], false));

    let delete = Delete {
        note: note.clone(),
        id: id("d"),
    };
    home.it.delete(&dot("ana"), delete).await.unwrap();
    let (notes, list, after) = home.told("bo", &after).await;
    assert_eq!((notes, list), (vec![], true));
    // Away all the while, he hears it at once, from another server too.
    let missed = home.another().updates(&bo, Some(&start.after)).await;
    let Some(Told::Changed { notes, list, .. }) = missed.unwrap().told else {
        panic!("told nothing")
    };
    assert_eq!((notes, list), (vec![], true));

    assert!(!home.told("bo", &after).await.1);
    let later = Cursor("99999".into());
    let refused = home.it.updates(&bo, Some(&later)).await;
    assert_eq!(code(refused), Code::ResumeExpired);
    let refused = home.it.updates(&bo, Some(&Cursor("x".into()))).await;
    assert_eq!(code(refused), Code::BadRequest);
}

#[tokio::test]
async fn one_makes_only_so_many() {
    let home = Home::new();
    let mut last = None;
    for n in 0..MAX_MADE {
        last = Some(home.make("ana", &format!("n{n}"), text("")).await.id);
    }
    let ana = dot("ana");
    let refused = home.it.make(&ana, make("more", text(""))).await;
    assert_eq!(code(refused), Code::TooMuch);
    // One already made is answered all the same, and a deleted one does not
    // count.
    home.make("ana", "n0", text("")).await;
    let delete = Delete {
        note: last.unwrap(),
        id: id("d"),
    };
    home.it.delete(&ana, delete).await.unwrap();
    home.make("ana", "more", text("")).await;
}

/// A log with something in it that was not written from here.
#[tokio::test]
async fn a_note_that_does_not_read_holds_up_no_other() {
    let home = Home::new();
    let bad = home.make("ana", "bad", text("x")).await.id;
    let good = home.make("ana", "good", text("x")).await.id;
    let log = format!("note/{bad}");
    home.store.append(&log, "later", "{}").await.unwrap();
    let never = NoteId::made(&dot("ana"), &id("never"));
    let log = format!("note/{never}");
    home.store.append(&log, "later", "{}").await.unwrap();
    home.store.append("other/x", "x", "{}").await.unwrap();

    assert_eq!(home.titles("ana").await, ["good"]);
    home.write(&good, "ana", "y").await.unwrap();
    assert_eq!(code(home.get(&bad, "ana").await), Code::Storage);
    assert_eq!(code(home.write(&bad, "ana", "y").await), Code::Storage);
    // Only who has it learns even that.
    assert_eq!(code(home.get(&bad, "bo").await), Code::NotFound);
    let refused = home.it.make(&dot("ana"), make("never", text("x"))).await;
    assert_eq!(code(refused), Code::Storage);
}
