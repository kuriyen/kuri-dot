//! What a note is held to, entry by entry.

use kuri_dot_note::entry::{MAX_ITEM, MAX_ITEMS, MAX_TITLE, MAX_WORDS};
use kuri_dot_note::note::{Body, MAX_SHARED};
use kuri_dot_note::{Code, Dot, Entry, Fact, Id, New, Note, To, What};

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

fn new(name: &str) -> New {
    New {
        id: id(name),
        text: name.into(),
    }
}

/// A note and how many entries it was told, each at the time of its number.
struct Told {
    note: Note,
    number: u64,
}

fn begin(what: What) -> Result<Told, Code> {
    let title = "a".into();
    let first = Entry {
        id: id("e1"),
        by: dot("ana"),
        at: 1,
        fact: Fact::Made { title, what },
    };
    let note = Note::begin(1, &first).map_err(|fault| fault.code)?;
    Ok(Told { note, number: 1 })
}

fn text(text: &str) -> Told {
    let text = text.into();
    begin(What::Text { text }).unwrap()
}

fn list(items: &[&str]) -> Told {
    let items = items.iter().map(|name| new(name)).collect();
    begin(What::List { items }).unwrap()
}

impl Told {
    /// The entry is named by its number.
    fn say(&mut self, by: &str, fact: Fact) -> Result<(), Code> {
        self.number += 1;
        let entry = Entry {
            id: id(&format!("e{}", self.number)),
            by: dot(by),
            at: self.number,
            fact,
        };
        let done = self.note.apply(self.number, &entry);
        assert_eq!(self.note.newest(), self.number);
        let written = self.note.written(&entry.id).unwrap();
        assert_eq!(written.refused, done.as_ref().err().cloned());
        done.map_err(|fault| fault.code)
    }

    fn share(&mut self, with: &str) {
        self.say("ana", Fact::Shared { with: dot(with) }).unwrap();
    }

    /// The items by name, those done with a `+`.
    fn items(&self) -> Vec<String> {
        let Body::List(items) = self.note.body() else {
            panic!("no list")
        };
        let item = |item: &kuri_dot_note::note::Item| match item.done {
            Some(_) => format!("+{}", item.id),
            None => item.id.to_string(),
        };
        items.iter().map(item).collect()
    }
}

fn wrote(seen: &str, text: &str) -> Fact {
    let (seen, text) = (id(seen), text.into());
    Fact::Wrote { seen, text }
}

fn added(items: &[&str], to: To) -> Fact {
    let items = items.iter().map(|name| new(name)).collect();
    Fact::Added { items, to }
}

fn ticked(items: &[&str], done: bool) -> Fact {
    let items = items.iter().map(|name| id(name)).collect();
    Fact::Ticked { items, done }
}

fn removed(items: &[&str]) -> Fact {
    let items = items.iter().map(|name| id(name)).collect();
    Fact::Removed { items }
}

fn moved(item: &str, to: To) -> Fact {
    let item = id(item);
    Fact::Moved { item, to }
}

fn worded(item: &str, seen: &str, text: &str) -> Fact {
    Fact::Worded {
        item: id(item),
        seen: id(seen),
        text: text.into(),
    }
}

fn after(item: &str) -> To {
    To::After { item: id(item) }
}

#[test]
fn a_note_is_its_owners_until_it_is_shared() {
    let mut told = text("x");
    assert!(told.note.has(&dot("ana")));
    assert_eq!(told.say("bo", wrote("e1", "y")), Err(Code::NotFound));
    told.share("bo");
    told.say("bo", wrote("e1", "y")).unwrap();
    assert_eq!(told.note.last(), (&dot("bo"), 4));

    // All but this.
    let to_cy = || Fact::Shared { with: dot("cy") };
    assert_eq!(told.say("bo", to_cy()), Err(Code::NotAllowed));
    assert_eq!(told.say("bo", Fact::Deleted {}), Err(Code::NotAllowed));
    told.share("cy");
    let out = |who: &str| Fact::Unshared { with: dot(who) };
    assert_eq!(told.say("bo", out("cy")), Err(Code::NotAllowed));
    assert_eq!(told.say("bo", out("ana")), Err(Code::BadRequest));
    assert_eq!(told.say("ana", out("ana")), Err(Code::BadRequest));
    let to_ana = Fact::Shared { with: dot("ana") };
    assert_eq!(told.say("ana", to_ana), Err(Code::BadRequest));

    // Anyone leaves, and the owner takes out anyone.
    told.say("bo", out("bo")).unwrap();
    assert_eq!(told.say("bo", wrote("e4", "z")), Err(Code::NotFound));
    told.say("ana", out("cy")).unwrap();
    assert!(told.note.shared().is_empty());
    // Neither is a change of what it says; and what bo said still is his.
    assert_eq!(told.note.last(), (&dot("bo"), 4));
    assert!(told.note.hands().contains(&dot("bo")));
    assert!(!told.note.hands().contains(&dot("cy")));
}

#[test]
fn a_deleted_note_is_nobodys() {
    let mut told = text("x");
    told.share("bo");
    told.say("ana", Fact::Deleted {}).unwrap();
    for who in ["ana", "bo"] {
        assert!(!told.note.has(&dot(who)));
        assert_eq!(told.say(who, wrote("e1", "y")), Err(Code::NotFound));
    }
}

#[test]
fn of_two_who_change_the_same_words_the_second_is_told() {
    let mut told = text("x");
    told.share("bo");
    told.say("ana", wrote("e1", "ana's")).unwrap();
    assert_eq!(told.say("bo", wrote("e1", "bo's")), Err(Code::Changed));
    told.say("bo", wrote("e3", "both's")).unwrap();
    // A title is no part of the text.
    let title = "b".into();
    told.say("ana", Fact::Titled { title }).unwrap();
    told.say("bo", wrote("e5", "and more")).unwrap();
    assert_eq!(told.note.title(), "b");

    let mut told = list(&["a", "b"]);
    told.share("bo");
    told.say("ana", worded("a", "e1", "ana's")).unwrap();
    let refused = told.say("bo", worded("a", "e1", "bo's"));
    assert_eq!(refused, Err(Code::Changed));
    // Each item has its own.
    told.say("bo", worded("b", "e1", "bo's")).unwrap();
    told.say("bo", worded("a", "e3", "bo's")).unwrap();
}

#[test]
fn items_go_where_they_are_put() {
    let mut told = list(&["a", "b", "c"]);
    told.say("ana", added(&["d", "e"], after("a"))).unwrap();
    assert_eq!(told.items(), ["a", "d", "e", "b", "c"]);
    told.say("ana", added(&["f"], To::First {})).unwrap();
    told.say("ana", added(&["g"], To::Last {})).unwrap();
    assert_eq!(told.items(), ["f", "a", "d", "e", "b", "c", "g"]);

    told.say("ana", moved("a", after("c"))).unwrap();
    assert_eq!(told.items(), ["f", "d", "e", "b", "c", "a", "g"]);
    told.say("ana", moved("g", after("f"))).unwrap();
    assert_eq!(told.items(), ["f", "g", "d", "e", "b", "c", "a"]);
    told.say("ana", moved("f", To::Last {})).unwrap();
    told.say("ana", moved("a", To::First {})).unwrap();
    assert_eq!(told.items(), ["a", "g", "d", "e", "b", "c", "f"]);

    // Someone took away what it was to go after.
    told.say("ana", removed(&["g", "d", "e", "b"])).unwrap();
    told.say("ana", added(&["h"], after("b"))).unwrap();
    told.say("ana", moved("a", after("g"))).unwrap();
    assert_eq!(told.items(), ["c", "f", "h", "a"]);

    let refused = told.say("ana", moved("a", after("a")));
    assert_eq!(refused, Err(Code::BadRequest));
    let refused = told.say("ana", moved("b", To::First {}));
    assert_eq!(refused, Err(Code::NotFound));
    let refused = told.say("ana", worded("b", "e1", "x"));
    assert_eq!(refused, Err(Code::NotFound));
}

#[test]
fn an_item_is_ticked_by_who_was_first() {
    let mut told = list(&["a", "b", "c"]);
    told.share("bo");
    told.say("bo", ticked(&["a", "b"], true)).unwrap();
    assert_eq!(told.items(), ["+a", "+b", "c"]);
    // Again, by another, and with one that is not there: nothing is new.
    told.say("ana", ticked(&["a", "gone"], true)).unwrap();
    assert_eq!(told.note.last(), (&dot("bo"), 3));
    let Body::List(items) = told.note.body() else {
        panic!("no list")
    };
    assert_eq!(items[0].done, Some((dot("bo"), 3)));

    told.say("ana", ticked(&["a", "b", "c"], false)).unwrap();
    assert_eq!(told.items(), ["a", "b", "c"]);
    // Other words are still the same thing to do.
    told.say("ana", ticked(&["a"], true)).unwrap();
    told.say("ana", worded("a", "e1", "x")).unwrap();
    assert_eq!(told.items(), ["+a", "b", "c"]);
}

#[test]
fn what_was_removed_may_be_put_back() {
    let mut told = list(&["a", "b"]);
    let twice = told.say("ana", added(&["a"], To::Last {}));
    assert_eq!(twice, Err(Code::Conflict));
    let twice = told.say("ana", added(&["c", "c"], To::Last {}));
    assert_eq!(twice, Err(Code::Conflict));
    told.say("ana", removed(&["a", "gone"])).unwrap();
    told.say("ana", added(&["a"], To::First {})).unwrap();
    assert_eq!(told.items(), ["a", "b"]);
}

#[test]
fn text_has_no_items_and_a_list_no_text() {
    let mut told = text("x");
    for fact in [
        added(&["a"], To::Last {}),
        worded("a", "e1", "x"),
        ticked(&["a"], true),
        moved("a", To::Last {}),
        removed(&["a"]),
    ] {
        assert_eq!(told.say("ana", fact), Err(Code::BadRequest));
    }
    let mut told = list(&["a"]);
    assert_eq!(told.say("ana", wrote("e1", "x")), Err(Code::BadRequest));
}

#[test]
fn there_is_only_so_much_in_a_note() {
    let long = "字".repeat(MAX_TITLE + 1);
    let mut told = text("x");
    let title = long.clone();
    let refused = told.say("ana", Fact::Titled { title });
    assert_eq!(refused, Err(Code::TooMuch));
    let title = "two\nlines".into();
    let refused = told.say("ana", Fact::Titled { title });
    assert_eq!(refused, Err(Code::BadContent));
    let most = "x".repeat(MAX_WORDS);
    told.say("ana", wrote("e1", &most)).unwrap();
    let refused = told.say("ana", wrote("e4", &format!("{most}x")));
    assert_eq!(refused, Err(Code::TooMuch));
    let text = format!("{most}x");
    assert_eq!(begin(What::Text { text }).err(), Some(Code::TooMuch));

    // Of items as many, and of so many words together.
    let named = |n: usize, text: &str| New {
        id: id(&format!("i{n}")),
        text: text.into(),
    };
    let items: Vec<New> = (0..MAX_ITEMS).map(|n| named(n, "")).collect();
    let mut told = begin(What::List { items }).unwrap();
    let refused = told.say("ana", added(&["a"], To::Last {}));
    assert_eq!(refused, Err(Code::TooMuch));
    let item = "字".repeat(MAX_ITEM);
    let refused = told.say("ana", worded("i0", "e1", &format!("{item}字")));
    assert_eq!(refused, Err(Code::TooMuch));
    let refused = told.say("ana", worded("i0", "e1", "a\tb"));
    assert_eq!(refused, Err(Code::BadContent));
    let fit = MAX_WORDS / item.len();
    for n in 0..fit {
        told.say("ana", worded(&format!("i{n}"), "e1", &item))
            .unwrap();
    }
    let one = format!("i{fit}");
    let refused = told.say("ana", worded(&one, "e1", &item));
    assert_eq!(refused, Err(Code::TooMuch));
    // What is there already does not count twice.
    let seen = told.note.body().clone();
    let Body::List(seen) = seen else {
        panic!("no list")
    };
    let seen = seen[0].words.version.to_string();
    told.say("ana", worded("i0", &seen, &item)).unwrap();
    told.say("ana", removed(&["i1"])).unwrap();
    told.say("ana", worded(&one, "e1", &item)).unwrap();
}

#[test]
fn a_note_is_shared_with_only_so_many() {
    let mut told = text("x");
    for n in 0..MAX_SHARED {
        told.share(&format!("d{n}"));
    }
    let one_more = Fact::Shared { with: dot("bo") };
    assert_eq!(told.say("ana", one_more), Err(Code::TooMuch));
    // One who has it is not one more.
    told.share("d0");
}

#[test]
fn a_note_begins_once_and_first() {
    let mut told = text("x");
    let title = "b".into();
    let text = String::new();
    let what = What::Text { text };
    let again = told.say("ana", Fact::Made { title, what });
    assert_eq!(again, Err(Code::Conflict));
    let entry = Entry {
        id: id("e1"),
        by: dot("ana"),
        at: 1,
        fact: Fact::Deleted {},
    };
    assert_eq!(Note::begin(1, &entry).unwrap_err().code, Code::NotFound);
}

/// What is in a log is read for as long as there are logs.
#[test]
fn entries_are_written_as_they_always_were() {
    for (fact, json) in [
        (
            Fact::Made {
                title: "t".into(),
                what: What::Text { text: "x".into() },
            },
            r#"{"fact":"made","title":"t","what":{"type":"text","text":"x"}}"#,
        ),
        (
            Fact::Made {
                title: "t".into(),
                what: What::List {
                    items: vec![new("a")],
                },
            },
            r#"{"fact":"made","title":"t","what":{"type":"list","items":[{"id":"a","text":"a"}]}}"#,
        ),
        (
            Fact::Titled { title: "t".into() },
            r#"{"fact":"titled","title":"t"}"#,
        ),
        (
            wrote("e1", "x"),
            r#"{"fact":"wrote","seen":"e1","text":"x"}"#,
        ),
        (
            added(&["a"], after("b")),
            r#"{"fact":"added","items":[{"id":"a","text":"a"}],"to":{"type":"after","item":"b"}}"#,
        ),
        (
            worded("a", "e1", "x"),
            r#"{"fact":"worded","item":"a","seen":"e1","text":"x"}"#,
        ),
        (
            ticked(&["b", "a"], true),
            r#"{"fact":"ticked","items":["a","b"],"done":true}"#,
        ),
        (
            moved("a", To::First {}),
            r#"{"fact":"moved","item":"a","to":{"type":"first"}}"#,
        ),
        (
            moved("a", To::Last {}),
            r#"{"fact":"moved","item":"a","to":{"type":"last"}}"#,
        ),
        (removed(&["a"]), r#"{"fact":"removed","items":["a"]}"#),
        (
            Fact::Shared { with: dot("bo") },
            r#"{"fact":"shared","with":"bo"}"#,
        ),
        (
            Fact::Unshared { with: dot("bo") },
            r#"{"fact":"unshared","with":"bo"}"#,
        ),
        (Fact::Deleted {}, r#"{"fact":"deleted"}"#),
    ] {
        let entry = Entry {
            id: id("e"),
            by: dot("ana"),
            at: 7,
            fact,
        };
        let json = format!(r#"{{"id":"e","by":"ana","at":7,"fact":{json}}}"#);
        assert_eq!(serde_json::to_string(&entry).unwrap(), json);
        assert_eq!(serde_json::from_str::<Entry>(&json).unwrap(), entry);
    }
}

#[test]
fn a_name_is_one_entrys() {
    let mut told = text("one");
    let wrote = |name: &str, by: &str, seen: &str, text: &str| Entry {
        id: id(name),
        by: dot(by),
        at: 9,
        fact: Fact::Wrote {
            seen: id(seen),
            text: text.into(),
        },
    };
    told.note.apply(2, &wrote("w", "ana", "e1", "two")).unwrap();
    // Not the first's again, nor another's.
    for (number, name) in [(3, "w"), (4, "e1")] {
        let again = told.note.apply(number, &wrote(name, "ana", "w", "three"));
        assert_eq!(again.unwrap_err().code, Code::Conflict);
    }
    let Body::Text(words) = told.note.body() else {
        panic!("no text")
    };
    assert_eq!((words.text.as_str(), &words.version), ("two", &id("w")));
    let first = told.note.written(&id("w")).unwrap();
    assert_eq!((first.number, &first.refused), (2, &None));
}
