//! What is asked of notes and what they answer, whatever carries it.
//!
//! As with chat, no log and no number shows here. A note is named by its id,
//! an item by the note's and its own, and what someone saw of some words by
//! their version.
//!
//! Each request that changes something has an `id`, which names the request:
//! sent again, it is done once. Each is answered with the note as it is then
//! ([`Changed`]).

use std::collections::BTreeSet;

use kuri_dot_log::{Dot, Id};
use serde::{Deserialize, Serialize};

use crate::entry::{New, To, What};
use crate::id::NoteId;

/// A place in what changed, or in a list that goes on, given back as it
/// came. What it says is the notes' own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Cursor(pub String);

/// The asker's notes, their own and those shared with them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Those after this place: [`Notes::next`].
    #[serde(default)]
    pub after: Option<Cursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    /// The last changed first.
    pub notes: Vec<Brief>,
    /// There are more after this place. One that is changed in the meantime
    /// goes before it: whoever follows is told.
    pub next: Option<Cursor>,
}

/// A note in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub id: NoteId,
    pub title: String,
    pub what: Start,
    #[serde(flatten)]
    pub about: About,
}

/// How a note begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Start {
    Text {
        /// Its first characters, at most
        /// [`MAX_START`](crate::notes::MAX_START).
        start: String,
    },
    List {
        /// How many items it has, and how many of them are done.
        items: u32,
        done: u32,
        /// The first that are still to do, at most
        /// [`MAX_FIRST`](crate::notes::MAX_FIRST).
        first: Vec<String>,
    },
}

/// Whose a note is, and who has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub owner: Dot,
    /// The owner is gone. The note is still there for who has it, and nobody
    /// can share or delete it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    /// Those it is shared with, but for those who are gone.
    pub shared: Vec<Shared>,
    /// When it was made, in Unix milliseconds.
    pub made: u64,
    /// Who last changed what it says, and when.
    pub by: Dot,
    pub at: u64,
}

/// Someone a note is shared with, who may change it as its owner may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub dot: Dot,
}

/// All of one note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Get {
    pub note: NoteId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteView {
    pub id: NoteId,
    pub title: String,
    pub what: Body,
    #[serde(flatten)]
    pub about: About,
}

/// What a note says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Body {
    Text {
        text: String,
        /// Give it as `seen` to change the text.
        version: Id,
    },
    List {
        items: Vec<Item>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    pub text: String,
    /// Give it as `seen` to change the item's text.
    pub version: Id,
    /// Who ticked it, and when; none if it is still to do.
    pub done: Option<Done>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Done {
    pub by: Dot,
    pub at: u64,
}

/// A new note, which only the asker sees until it is shared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Make {
    pub id: Id,
    pub title: String,
    pub what: What,
}

/// Calls a note this. Of two who do at once, the later has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Title {
    pub note: NoteId,
    pub id: Id,
    pub title: String,
}

/// Changes a note's text to `text`. `seen` is the version the asker saw: if
/// it is not the last any more, they are refused with `changed`, and read the
/// note again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    pub note: NoteId,
    pub id: Id,
    pub seen: Id,
    pub text: String,
}

/// Puts items on a list, one after another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub note: NoteId,
    pub id: Id,
    pub items: Vec<New>,
    pub to: To,
}

/// Changes what an item says. `seen` is as in [`Write`], of the item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reword {
    pub note: NoteId,
    pub id: Id,
    pub item: Id,
    pub seen: Id,
    pub text: String,
}

/// Says that items are done, or are not after all. One that is not on the
/// list any more is passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tick {
    pub note: NoteId,
    pub id: Id,
    pub items: BTreeSet<Id>,
    pub done: bool,
}

/// Puts an item elsewhere on its list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub note: NoteId,
    pub id: Id,
    pub item: Id,
    pub to: To,
}

/// Takes items off a list. One that is not on it any more is passed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    pub note: NoteId,
    pub id: Id,
    pub items: BTreeSet<Id>,
}

/// Shares a note with someone, who may then change it as its owner may. Only
/// the owner does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    pub note: NoteId,
    pub id: Id,
    pub with: Dot,
}

/// Takes someone out of a note: the owner anyone, and anyone themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unshare {
    pub note: NoteId,
    pub id: Id,
    pub with: Dot,
}

/// Does away with a note, for everyone. Only the owner does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub note: NoteId,
    pub id: Id,
}

/// What became of a note that was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// The note as it is now; none if it is no more, or not the asker's to
    /// see.
    pub note: Option<NoteView>,
}

/// The asker's notes as they change, from now on or from the [`Told`] whose
/// cursor is `after`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    #[serde(default)]
    pub after: Option<Cursor>,
}

/// What someone who follows is told. More kinds may come: one that is not
/// known is passed over.
///
/// It says what to read again and not what happened, so nobody is away too
/// long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Told {
    /// The first: whatever changes after this is told.
    Ready { cursor: Cursor },
    Changed {
        /// These are not as they were.
        notes: Vec<NoteId>,
        /// Nor is which notes the asker has: one is new to them, or they have
        /// one no longer.
        list: bool,
        /// Give it to [`Follow`] to go on after this.
        cursor: Cursor,
    },
    /// Nothing, but whoever listens knows that it still would be told.
    Heartbeat {},
    /// The last, when it ends for a reason: a [`Fault`](crate::Fault), as it
    /// prints.
    End { fault: String },
}
