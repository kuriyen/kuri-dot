//! A note: its log folded, and the rules an entry is held to.
//!
//! - Whoever made a note owns it, for good, and nobody else sees it until
//!   they share it. Who it is shared with may do all with it that its owner
//!   may, but share it and delete it. Anyone but the owner may be out of it.
//! - A note is text or a list, and stays that.
//! - Who changes words says which version of them they saw, and is refused if
//!   it is not the last ([`Fact`]). Each item of a list has words of its own.
//! - What two do at once besides goes together: ticked twice, an item is
//!   ticked, by who was first; and an item that one removed is not there for
//!   the other to tick.

use std::collections::{BTreeSet, HashMap};

use kuri_dot_log::{Dot, Id};

use crate::entry::{Entry, Fact, MAX_ITEMS, MAX_WORDS, New, To, What, check_item, check_title};
use crate::fault::{Code, Fault};

/// With how many one note may be shared.
pub const MAX_SHARED: usize = 100;

/// A note as its log says up to some number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    owner: Dot,
    /// When it was made.
    made: u64,
    title: String,
    body: Body,
    shared: BTreeSet<Dot>,
    /// Everyone who ever changed what it says: any of it may be theirs.
    hands: BTreeSet<Dot>,
    /// Who last changed what it says, and when.
    last: (Dot, u64),
    deleted: bool,
    /// Every entry of the log by its writer's name for it.
    written: HashMap<Id, Written>,
    newest: u64,
}

/// What became of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub number: u64,
    /// Why it was left out, if it was.
    pub refused: Option<Fault>,
}

/// What a note says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Text(Words),
    List(Vec<Item>),
}

/// Words that are changed as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub text: String,
    /// The entry that last said them, which whoever changes them next names.
    pub version: Id,
}

/// One item of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: Id,
    pub words: Words,
    /// Who ticked it, and when; none if it is still to do.
    pub done: Option<(Dot, u64)>,
}

fn no<T>(code: Code, detail: impl Into<String>) -> Result<T, Fault> {
    Err(Fault::new(code, detail))
}

impl Note {
    /// The note that `first`, written as `number`, begins.
    pub fn begin(number: u64, first: &Entry) -> Result<Note, Fault> {
        let Fact::Made { title, what } = &first.fact else {
            return no(Code::NotFound, "the note has not begun");
        };
        check_title(title)?;
        let body = match what {
            What::Text { text } => Body::Text(Words {
                text: text.clone(),
                version: first.id.clone(),
            }),
            What::List { items } => {
                check_new(&[], items)?;
                Body::List(items.iter().map(|new| Item::new(new, &first.id)).collect())
            }
        };
        room(body.words())?;
        let refused = None;
        Ok(Note {
            owner: first.by.clone(),
            made: first.at,
            title: title.clone(),
            body,
            shared: BTreeSet::new(),
            hands: BTreeSet::from([first.by.clone()]),
            last: (first.by.clone(), first.at),
            deleted: false,
            written: HashMap::from([(first.id.clone(), Written { number, refused })]),
            newest: number,
        })
    }

    /// Whether `entry` would be allowed now. An entry is checked before it
    /// is written, so that hardly any is ever refused in the log.
    ///
    /// Whether someone may be with the others of the note is not among it:
    /// only the host knows, and is asked first.
    pub fn check(&self, entry: &Entry) -> Result<(), Fault> {
        let by = &entry.by;
        if !self.has(by) {
            return no(Code::NotFound, "no such note");
        }
        // A log has one entry of a name, whatever it says: a version is one's
        // name.
        if self.written.contains_key(&entry.id) {
            return no(Code::Conflict, format!("{} was used already", entry.id));
        }
        let owns = *by == self.owner;
        match &entry.fact {
            Fact::Made { .. } => no(Code::Conflict, "the note has begun already"),
            Fact::Titled { title } => check_title(title),
            Fact::Wrote { seen, text } => {
                let Body::Text(words) = &self.body else {
                    return no(Code::BadRequest, "it is a list: change its items");
                };
                words.last(seen)?;
                room(text.len())
            }
            Fact::Added { items, .. } => {
                let there = self.items()?;
                check_new(there, items)?;
                let new: usize = items.iter().map(|new| new.text.len()).sum();
                room(self.body.words() + new)
            }
            Fact::Worded { item, seen, text } => {
                let item = self.item(item)?;
                item.words.last(seen)?;
                check_item(text)?;
                room(self.body.words() - item.words.text.len() + text.len())
            }
            Fact::Ticked { .. } | Fact::Removed { .. } => self.items().map(|_| ()),
            Fact::Moved { item, to } => {
                self.item(item)?;
                match to {
                    To::After { item: after } if after == item => {
                        no(Code::BadRequest, "an item does not go after itself")
                    }
                    _ => Ok(()),
                }
            }
            Fact::Shared { .. } if !owns => no(Code::NotAllowed, "only its owner shares a note"),
            Fact::Shared { with } if *with == self.owner => {
                no(Code::BadRequest, "it is its owner's already")
            }
            Fact::Shared { with } => {
                if self.shared.len() >= MAX_SHARED && !self.shared.contains(with) {
                    return no(Code::TooMuch, format!("shared with {MAX_SHARED} already"));
                }
                Ok(())
            }
            Fact::Unshared { with } if *with == self.owner => {
                no(Code::BadRequest, "it stays its owner's")
            }
            Fact::Unshared { with } if !owns && with != by => no(
                Code::NotAllowed,
                "only its owner takes others out of a note",
            ),
            Fact::Unshared { .. } => Ok(()),
            Fact::Deleted {} if !owns => no(Code::NotAllowed, "only its owner deletes a note"),
            Fact::Deleted {} => Ok(()),
        }
    }

    fn items(&self) -> Result<&[Item], Fault> {
        match &self.body {
            Body::List(items) => Ok(items),
            Body::Text(_) => no(Code::BadRequest, "it is text and has no items"),
        }
    }

    fn item(&self, id: &Id) -> Result<&Item, Fault> {
        let item = self.items()?.iter().find(|item| item.id == *id);
        item.ok_or_else(|| Fault::new(Code::NotFound, "no such item"))
    }

    /// Makes the change `entry` says, written as `number`, if it is allowed
    /// where it stands. If not, only the newest number changes: the log
    /// holds the entry, and everyone who folds the log leaves it out.
    pub fn apply(&mut self, number: u64, entry: &Entry) -> Result<(), Fault> {
        debug_assert!(number > self.newest);
        self.newest = number;
        let checked = self.check(entry);
        // A second of the name was refused: the name is the first's.
        let refused = checked.as_ref().err().cloned();
        self.written
            .entry(entry.id.clone())
            .or_insert(Written { number, refused });
        checked?;
        if self.say(entry) {
            self.hands.insert(entry.by.clone());
            self.last = (entry.by.clone(), entry.at);
        }
        Ok(())
    }

    /// Makes the change, and answers whether the note says anything else than
    /// before.
    fn say(&mut self, entry: &Entry) -> bool {
        let words = |text: &String| Words {
            text: text.clone(),
            version: entry.id.clone(),
        };
        match (&entry.fact, &mut self.body) {
            (Fact::Titled { title }, _) => {
                let other = self.title != *title;
                self.title.clone_from(title);
                other
            }
            (Fact::Wrote { text, .. }, Body::Text(now)) => {
                *now = words(text);
                true
            }
            (Fact::Added { items: new, to }, Body::List(items)) => {
                let at = place(items, to);
                items.splice(at..at, new.iter().map(|new| Item::new(new, &entry.id)));
                !new.is_empty()
            }
            (Fact::Worded { item, text, .. }, Body::List(items)) => {
                let item = items.iter_mut().find(|there| there.id == *item);
                item.expect("checked").words = words(text);
                true
            }
            (Fact::Ticked { items: which, done }, Body::List(items)) => {
                let mut other = false;
                for item in items.iter_mut().filter(|item| which.contains(&item.id)) {
                    if item.done.is_some() != *done {
                        item.done = done.then(|| (entry.by.clone(), entry.at));
                        other = true;
                    }
                }
                other
            }
            (Fact::Moved { item, to }, Body::List(items)) => {
                let from = items.iter().position(|there| there.id == *item);
                let from = from.expect("checked");
                let item = items.remove(from);
                let at = place(items, to);
                items.insert(at, item);
                at != from
            }
            (Fact::Removed { items: which }, Body::List(items)) => {
                let before = items.len();
                items.retain(|item| !which.contains(&item.id));
                items.len() < before
            }
            (Fact::Shared { with }, _) => {
                self.shared.insert(with.clone());
                false
            }
            (Fact::Unshared { with }, _) => {
                self.shared.remove(with);
                false
            }
            (Fact::Deleted {}, body) => {
                // Nobody asks for any of it again.
                *body = Body::List(Vec::new());
                self.deleted = true;
                false
            }
            (Fact::Made { .. }, _)
            | (Fact::Wrote { .. }, Body::List(_))
            | (
                Fact::Added { .. }
                | Fact::Worded { .. }
                | Fact::Ticked { .. }
                | Fact::Moved { .. }
                | Fact::Removed { .. },
                Body::Text(_),
            ) => unreachable!("refused by check"),
        }
    }

    pub fn owner(&self) -> &Dot {
        &self.owner
    }

    /// When it was made.
    pub fn made(&self) -> u64 {
        self.made
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    /// With whom it is shared.
    pub fn shared(&self) -> &BTreeSet<Dot> {
        &self.shared
    }

    /// Everyone who ever changed what it says.
    pub fn hands(&self) -> &BTreeSet<Dot> {
        &self.hands
    }

    /// Who last changed what it says, and when.
    pub fn last(&self) -> (&Dot, u64) {
        (&self.last.0, self.last.1)
    }

    /// Whether `dot` owns it or has it shared with them. Of one that is
    /// deleted, nobody does.
    pub fn has(&self, dot: &Dot) -> bool {
        !self.deleted && (*dot == self.owner || self.shared.contains(dot))
    }

    /// Those who have it.
    pub(crate) fn having(&self) -> BTreeSet<Dot> {
        let all = std::iter::once(&self.owner).chain(&self.shared);
        all.filter(|dot| self.has(dot)).cloned().collect()
    }

    /// Everyone it is about: who has it, and who wrote in it.
    pub(crate) fn dots(&self) -> impl Iterator<Item = &Dot> {
        let having = std::iter::once(&self.owner).chain(&self.shared);
        having.chain(&self.hands)
    }

    /// The newest number folded, an entry left out included.
    pub fn newest(&self) -> u64 {
        self.newest
    }

    /// What became of the entry its writer named `id`, if there is one.
    pub fn written(&self, id: &Id) -> Option<&Written> {
        self.written.get(id)
    }
}

impl Words {
    fn last(&self, seen: &Id) -> Result<(), Fault> {
        if self.version != *seen {
            return no(Code::Changed, "someone changed it since");
        }
        Ok(())
    }
}

impl Item {
    fn new(new: &New, version: &Id) -> Item {
        Item {
            id: new.id.clone(),
            words: Words {
                text: new.text.clone(),
                version: version.clone(),
            },
            done: None,
        }
    }
}

impl Body {
    /// How many bytes of words it has.
    fn words(&self) -> usize {
        match self {
            Body::Text(words) => words.text.len(),
            Body::List(items) => items.iter().map(|item| item.words.text.len()).sum(),
        }
    }
}

fn room(words: usize) -> Result<(), Fault> {
    if words > MAX_WORDS {
        let detail = format!("{words} bytes of text: at most {MAX_WORDS}");
        return no(Code::TooMuch, detail);
    }
    Ok(())
}

/// Whether `new` may be on a list with those that are `there`.
fn check_new(there: &[Item], new: &[New]) -> Result<(), Fault> {
    if there.len() + new.len() > MAX_ITEMS {
        let detail = format!("a list has at most {MAX_ITEMS} items");
        return no(Code::TooMuch, detail);
    }
    let mut ids: BTreeSet<&Id> = there.iter().map(|item| &item.id).collect();
    for new in new {
        check_item(&new.text)?;
        if !ids.insert(&new.id) {
            return no(Code::Conflict, format!("{} is on the list already", new.id));
        }
    }
    Ok(())
}

/// How many of `items` go before what is put there.
fn place(items: &[Item], to: &To) -> usize {
    match to {
        To::First {} => 0,
        To::After { item } => {
            let there = items.iter().position(|there| there.id == *item);
            there.map_or(items.len(), |n| n + 1)
        }
        To::Last {} => items.len(),
    }
}
