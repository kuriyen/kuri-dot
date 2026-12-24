//! One entry of a calendar's log.

use std::collections::BTreeSet;

use jiff::civil::Date;
use kuri_dot_log::{Dot, Id};
use serde::{Deserialize, Serialize};

use crate::fault::{Code, Fault};
use crate::when::{Repeat, When};

/// The longest title, place and notes, in characters.
pub const MAX_TITLE: usize = 200;
pub const MAX_PLACE: usize = 500;
pub const MAX_NOTES: usize = 8000;

/// The longest name of a calendar, in characters.
pub const MAX_NAME: usize = 100;

/// The most dots invited to one event.
pub const MAX_GUESTS: usize = 500;

/// The most reminders of one event, and the longest before it, in minutes:
/// four weeks.
pub const MAX_REMINDERS: usize = 5;
pub const MAX_BEFORE: u32 = 4 * 7 * 24 * 60;

/// What a calendar's log holds under one number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The writer's own name for it. For [`Fact::Added`] it is the event's
    /// id from then on, and for [`Fact::Split`] the later event's.
    pub id: Id,
    /// Who wrote it, as the host proved them to be. Never taken from what a
    /// request says of itself. Of what the host says itself, once someone is
    /// gone: for [`Fact::HandedOver`] and [`Fact::Passed`] who takes over,
    /// and for [`Fact::Cleared`] and [`Fact::Deleted`] who is gone.
    pub by: Dot,
    /// When, in Unix milliseconds, by the server's clock. For people to
    /// read: no rule depends on it.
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
/// `seen` is the event's version as the writer had it: the id of the entry
/// that last changed it. An entry about an older version is refused where it
/// stands in the log, so that of two who change an event at once the second
/// is told, whichever server each of them asked.
///
/// `on` is one time of an event that repeats, named by the date it was to
/// begin on, where the event is.
///
/// As with chat, a program that does not know a fact cannot read the log
/// from there on: once there are logs, a new one is a new layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fact", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fact {
    /// The calendar of its writer's own begins, of which each dot has one.
    /// Always the first entry of its log.
    Own {},
    /// A calendar begins that its writer shares. Always the first entry of
    /// its log.
    Made { name: String },
    /// The calendar is called this.
    Named { name: String },
    /// The calendar is gone, with all that is on it. Its owner says so, or
    /// the host once they are gone.
    Deleted {},
    /// What `with` may do with the calendar; nothing if no level is said.
    Shared {
        with: With,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<Level>,
    },
    /// An event.
    Added { event: Event },
    /// The event is this instead: all its times, but those changed on their
    /// own whose dates it still has.
    Changed { event: Id, seen: Id, now: Event },
    /// One time of an event that repeats is this instead, or is not at all.
    Once {
        event: Id,
        seen: Id,
        on: Date,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        now: Option<What>,
    },
    /// An event that repeats ends before the time `on`, and from there on is
    /// another, `now`, if that is given. What was changed on its own and
    /// answered stays with the first.
    Split {
        event: Id,
        seen: Id,
        on: Date,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        now: Option<Event>,
    },
    /// The event is not to be.
    Cancelled { event: Id, seen: Id },
    /// The writer, who is invited, comes or does not: to all its times, or to
    /// the one `on`.
    Answered {
        event: Id,
        seen: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<Date>,
        answer: Reply,
    },
    /// The calendar, which was `from`'s, is `to`'s from now on, with all that
    /// is on it: a calendar that was made, and no dot's own. The host says
    /// so, as it does the next two.
    Passed { from: Dot, to: Dot },
    /// Of the events here that `from` organises, those that others are
    /// invited to and that have a time ending on the date `on` or later are
    /// `to`'s to organise from now on. The host says so, once `from` is gone.
    /// Nothing in it shows that: it is believed because only the host writes
    /// one. A host that takes entries from elsewhere takes none of these.
    /// Not on a calendar that was made: that is passed on whole.
    HandedOver { from: Dot, to: Dot, on: Date },
    /// The events here that `from` organises and that have a time ending on
    /// the date `on` or later are not to be: all of them, or those that are
    /// private.
    Cleared { from: Dot, on: Date, private: bool },
}

impl Fact {
    /// Whether it is about what is on a calendar, and not the calendar.
    pub(crate) fn is_of_events(&self) -> bool {
        match self {
            Fact::Own {}
            | Fact::Made { .. }
            | Fact::Named { .. }
            | Fact::Deleted {}
            | Fact::Passed { .. }
            | Fact::Shared { .. } => false,
            Fact::Added { .. }
            | Fact::Changed { .. }
            | Fact::Once { .. }
            | Fact::Split { .. }
            | Fact::Cancelled { .. }
            | Fact::Answered { .. }
            | Fact::HandedOver { .. }
            | Fact::Cleared { .. } => true,
        }
    }

    /// The event there is already that it is about, if it is about one.
    pub(crate) fn event(&self) -> Option<&Id> {
        match self {
            Fact::Changed { event, .. }
            | Fact::Once { event, .. }
            | Fact::Split { event, .. }
            | Fact::Cancelled { event, .. }
            | Fact::Answered { event, .. } => Some(event),
            _ => None,
        }
    }

    /// The time it sets, if it sets one.
    pub(crate) fn when(&self) -> Option<&When> {
        match self {
            Fact::Added { event } | Fact::Changed { now: event, .. } => Some(&event.what.when),
            Fact::Split { now, .. } => now.as_ref().map(|event| &event.what.when),
            Fact::Once { now, .. } => now.as_ref().map(|what| &what.when),
            _ => None,
        }
    }
}

/// Whom a calendar is shared with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum With {
    Dot {
        dot: Dot,
    },
    /// Everyone the calendar's owner can reach, as the host says it.
    Everyone {},
}

/// What someone may do with a calendar, each with all before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// See when something is on it, and not what.
    Busy,
    /// See what is on it, but for what is private.
    Read,
    /// Change what is on it, and see what is private.
    Write,
    /// Name it and share it.
    Manage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Yes,
    No,
    Maybe,
}

/// An event, with all its times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// What it is, at its first time.
    pub what: What,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    /// Who is invited, beside those the calendar is shared with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guests: Vec<Dot>,
}

/// What an event is at one time of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct What {
    /// May be empty: it is for whoever shows it to say so.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub when: When,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Those who may only read the calendar see that something is on, and
    /// not what.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
    /// It takes up nobody's time: a birthday.
    #[serde(default, skip_serializing_if = "is_false")]
    pub free: bool,
    /// When to remind of it, in minutes before it begins. A whole day begins
    /// at midnight where whoever is reminded is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remind: Vec<u32>,
}

fn is_false(b: &bool) -> bool {
    !b
}

impl Event {
    /// What must hold wherever and whenever the log is read. Whether its
    /// time zone is known is not among it: that is up to the program.
    pub fn check(&self) -> Result<(), Fault> {
        self.what.check()?;
        if let Some(repeat) = &self.repeat {
            repeat.check(self.what.when.first())?;
        }
        if self.guests.len() > MAX_GUESTS {
            return Err(Fault::new(
                Code::TooManyGuests,
                format!("{} guests: at most {MAX_GUESTS}", self.guests.len()),
            ));
        }
        let each: BTreeSet<&Dot> = self.guests.iter().collect();
        if each.len() < self.guests.len() {
            return content("a guest is there twice");
        }
        Ok(())
    }
}

impl What {
    /// Makes this, one time `on` of an event that was `was` and is `now`, go
    /// along with it in all that was not said of this one alone.
    pub(crate) fn follow(&mut self, was: &What, now: &What, on: Date) {
        fn follow<T: Clone + PartialEq>(one: &mut T, was: &T, now: &T) {
            if one == was {
                one.clone_from(now);
            }
        }
        follow(&mut self.title, &was.title, &now.title);
        follow(&mut self.place, &was.place, &now.place);
        follow(&mut self.notes, &was.notes, &now.notes);
        follow(&mut self.private, &was.private, &now.private);
        follow(&mut self.free, &was.free, &now.free);
        follow(&mut self.remind, &was.remind, &now.remind);
        if let (Some(was), Some(now)) = (was.when.on(on), now.when.on(on)) {
            follow(&mut self.when, &was, &now);
        }
    }

    pub fn check(&self) -> Result<(), Fault> {
        short("the title", &self.title, MAX_TITLE)?;
        short("the place", &self.place, MAX_PLACE)?;
        let notes = self.notes.chars().count();
        if notes > MAX_NOTES {
            return content(format!(
                "the notes have {notes} characters: at most {MAX_NOTES}"
            ));
        }
        if self.remind.len() > MAX_REMINDERS {
            return content(format!("at most {MAX_REMINDERS} reminders"));
        }
        if self.remind.iter().any(|before| *before > MAX_BEFORE) {
            return content(format!("a reminder is at most {MAX_BEFORE} minutes before"));
        }
        Ok(self.when.check()?)
    }
}

/// The name of a calendar.
pub(crate) fn check_name(name: &str) -> Result<(), Fault> {
    if name.trim().is_empty() {
        return content("a calendar has a name");
    }
    short("the name", name, MAX_NAME)
}

/// Text of one line.
fn short(what: &str, text: &str, most: usize) -> Result<(), Fault> {
    let length = text.chars().count();
    if length > most {
        return content(format!("{what} has {length} characters: at most {most}"));
    }
    if text.chars().any(char::is_control) {
        return content(format!("{what} is of one line, with no control characters"));
    }
    Ok(())
}

fn content<T>(detail: impl Into<String>) -> Result<T, Fault> {
    Err(Fault::new(Code::BadContent, detail))
}
