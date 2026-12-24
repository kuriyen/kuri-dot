//! One entry of a note's log.

use std::collections::BTreeSet;

use kuri_dot_log::{Dot, Id};
use serde::{Deserialize, Serialize};

use crate::fault::{Code, Fault};

/// The longest title and the longest item, in characters.
pub const MAX_TITLE: usize = 200;
pub const MAX_ITEM: usize = 500;

/// The most items on one list.
pub const MAX_ITEMS: usize = 500;

/// The most bytes of words in one note, its title aside. A whole note is one
/// answer, which a transport's frame must hold.
pub const MAX_WORDS: usize = 256 * 1024;

/// What a note's log holds under one number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The writer's own name for it.
    pub id: Id,
    /// Who wrote it, as the host proved them to be. Never taken from what a
    /// request says of itself.
    pub by: Dot,
    /// When, in Unix milliseconds, by the server's clock. For people to
    /// read, and to show what was changed last first.
    pub at: u64,
    pub fact: Fact,
}

impl Entry {
    /// Whether `other` is this entry sent again: the same writer saying the
    /// same thing under the same id, whenever it arrived.
    pub fn same(&self, other: &Entry) -> bool {
        self.id == other.id && self.by == other.by && self.fact == other.fact
    }
}

/// What an entry says.
///
/// `seen` is the version of the words the writer had before them: the id of
/// the entry that last said them. An entry about older words is refused where
/// it stands in the log, so that of two who change the same words at once the
/// second is told, whichever server each of them asked. All else that two do
/// at once goes together, and nobody is refused for it.
///
/// As with chat, a program that does not know a fact cannot read the log
/// from there on: once there are logs, a new one is a new layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fact", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fact {
    /// The note begins, and is its writer's. Always the first entry of its
    /// log, and only there.
    Made { title: String, what: What },
    /// The note is called this.
    Titled { title: String },
    /// The text is this instead.
    Wrote { seen: Id, text: String },
    /// These are on the list too, one after another.
    Added { items: Vec<New>, to: To },
    /// The item says this instead.
    Worded { item: Id, seen: Id, text: String },
    /// These are done, or are not after all.
    Ticked { items: BTreeSet<Id>, done: bool },
    /// The item is there instead.
    Moved { item: Id, to: To },
    /// These are not on the list any more.
    Removed { items: BTreeSet<Id> },
    /// `with` may do all with the note but share it and delete it.
    Shared { with: Dot },
    /// And no longer may.
    Unshared { with: Dot },
    /// The note is gone.
    Deleted {},
}

/// What a note is, as it is made. It stays what it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum What {
    Text {
        text: String,
    },
    /// Things to do.
    List {
        items: Vec<New>,
    },
}

/// An item that is not on the list yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct New {
    /// Picked as a request's is, at random. One that was removed may be put
    /// back under the id it had.
    pub id: Id,
    /// One line, which may be empty: someone may still be writing it.
    pub text: String,
}

/// Where on a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum To {
    First {},
    /// Right after this one; last, if someone removed that in the meantime.
    After {
        item: Id,
    },
    Last {},
}

/// The title of a note. May be empty: it is for whoever shows it to say so.
pub(crate) fn check_title(title: &str) -> Result<(), Fault> {
    line("the title", title, MAX_TITLE)
}

pub(crate) fn check_item(text: &str) -> Result<(), Fault> {
    line("an item", text, MAX_ITEM)
}

/// Text of one line.
fn line(what: &str, text: &str, most: usize) -> Result<(), Fault> {
    let length = text.chars().count();
    if length > most {
        let detail = format!("{what} has {length} characters: at most {most}");
        return Err(Fault::new(Code::TooMuch, detail));
    }
    if text.chars().any(char::is_control) {
        let detail = format!("{what} is of one line, with no control characters");
        return Err(Fault::new(Code::BadContent, detail));
    }
    Ok(())
}
