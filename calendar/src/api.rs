//! What is asked of calendars and what they answer, whatever carries it.
//!
//! As with chat, no log and no number shows here. An event is named by its
//! calendar and its id, one time of it by the date it was to begin on, and
//! what someone saw of it by its version.

use jiff::civil::Date;
use kuri_dot_log::{Dot, Id};
use serde::{Deserialize, Serialize};

use crate::entry::{Event, Level, Reply, What, With};
use crate::id::CalendarId;
use crate::when::When;

/// A place in what changed, given back as it came. What it says is the
/// calendars' own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Cursor(pub String);

/// The calendars the asker sees: their own, those they made, those shared
/// with them, and those anyone may read. With `of`, these dots' own instead,
/// as far as the asker sees them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    #[serde(default)]
    pub of: Option<Vec<Dot>>,
    /// Those after this one: [`Calendars::next`].
    #[serde(default)]
    pub after: Option<CalendarId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calendars {
    /// The asker's own first.
    pub calendars: Vec<CalendarView>,
    /// There are more after this one.
    pub next: Option<CalendarId>,
}

/// One calendar, with whom it is shared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub calendar: CalendarId,
}

/// A calendar, as the asker may use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarView {
    pub id: CalendarId,
    /// None for a dot's own, which is called after its owner. Where someone
    /// the asker is kept from named it, it is what the owner called it.
    pub name: Option<String>,
    pub owner: Dot,
    /// What the asker may do with it.
    pub level: Level,
    /// With whom it is shared; none unless the asker may change that, and
    /// none in a list. Those the asker is kept from are left out.
    pub shared: Option<Sharing>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sharing {
    /// What everyone may do whom its owner can reach; none for nothing.
    pub everyone: Option<Level>,
    pub dots: Vec<Shared>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub dot: Dot,
    pub level: Level,
}

/// A new calendar, which only the asker sees until it is shared. `id` names
/// the request, as in each that changes something: sent again, it is done
/// once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Make {
    pub id: Id,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Name {
    pub calendar: CalendarId,
    pub id: Id,
    pub name: String,
}

/// Says what `with` may do with a calendar: nothing without a `level`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    pub calendar: CalendarId,
    pub id: Id,
    pub with: With,
    #[serde(default)]
    pub level: Option<Level>,
}

/// Does away with a calendar and all that is on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub calendar: CalendarId,
    pub id: Id,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {}

/// What is on, on the days from `first` to `last` as days are in `zone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Between {
    pub first: Date,
    /// Included. At most [`MAX_DAYS`](crate::calendars::MAX_DAYS) in all.
    pub last: Date,
    /// The time zone of who looks, by its IANA name.
    pub zone: String,
    /// On these; without it, on all that [`List`] lists.
    #[serde(default)]
    pub calendars: Option<Vec<CalendarId>>,
    /// How many of the times to pass over: [`Times::next`].
    #[serde(default)]
    pub from: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Times {
    /// The first to begin first, and whole days before the rest of a day.
    pub times: Vec<TimeView>,
    /// There are more: ask again [`Between::from`] here. If something
    /// changes in between, one may be told twice or not at all; whoever
    /// follows is told to ask anew.
    pub next: Option<u32>,
}

/// One time that something is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeView {
    /// Which of the calendars asked for it is on. What someone is invited to
    /// is on their own, wherever it was made.
    pub on: CalendarId,
    /// In Unix milliseconds, a whole day being from midnight to midnight
    /// where the asker is.
    pub start: i64,
    pub end: i64,
    /// For whole days, the first and the last.
    pub days: Option<(Date, Date)>,
    /// The server does not know the event's time zone, and took it for the
    /// asker's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guess: bool,
    /// What it is; none if the asker sees only that something is.
    pub what: Option<Brief>,
}

/// An event at one time of it, in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    /// Where it was made, and its id there.
    pub calendar: CalendarId,
    pub event: Id,
    /// Which time of it, by the date it was to begin on.
    pub date: Date,
    /// As it was set, in its own time zone.
    pub when: When,
    pub title: String,
    pub place: String,
    pub private: bool,
    pub free: bool,
    /// In minutes before it begins. Whoever shows it reminds of it.
    pub remind: Vec<u32>,
    pub repeats: bool,
    /// How many are invited, as [`EventView::guests`] says it.
    pub guests: u32,
    /// Whether the asker is, and what they answered.
    pub invited: bool,
    pub answer: Option<Reply>,
    /// As [`EventView`] says them.
    pub organiser: Dot,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    /// Whether the asker may change it.
    pub change: bool,
}

/// When each of `dots` is busy, on days as in [`Between`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Busy {
    pub dots: Vec<Dot>,
    pub first: Date,
    /// Included. At most [`MAX_BUSY_DAYS`](crate::calendars::MAX_BUSY_DAYS).
    pub last: Date,
    pub zone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusyTimes {
    /// In the order they were asked for.
    pub dots: Vec<BusyDot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusyDot {
    pub dot: Dot,
    /// None if the asker does not see it, or there is no such dot.
    pub busy: Option<Vec<BusyTime>>,
}

/// A time someone is busy, whatever with: those that touch are one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusyTime {
    pub start: i64,
    pub end: i64,
    /// Whether they said that they come. Not if they were only invited, or
    /// answered `maybe`.
    pub sure: bool,
}

/// All of an event, at all its times or `on` one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Get {
    pub calendar: CalendarId,
    pub event: Id,
    #[serde(default)]
    pub on: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventView {
    pub calendar: CalendarId,
    pub id: Id,
    /// Give it as `seen` to change the event or to answer.
    pub version: Id,
    /// Who put it there, and when.
    pub by: Dot,
    pub at: u64,
    pub event: Event,
    /// The one time asked for, as it is.
    pub on: Option<OneView>,
    /// The dates of its times that were changed on their own, or are not at
    /// all.
    pub apart: Vec<Date>,
    /// Those invited, in order, with what they answered: for the time asked
    /// for, or for all. Those the asker is kept from are left out, here and in
    /// `event`, and then the asker may not change it.
    pub guests: Vec<Guest>,
    /// Who organises it: whose calendar it is on, or who took it over from
    /// them.
    pub organiser: Dot,
    /// They are gone, and nobody has taken it over yet. It stands, those
    /// invited see it and answer, and nobody can change it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
    /// Whether the asker may change it.
    pub change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneView {
    pub date: Date,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    pub dot: Dot,
    pub answer: Option<Reply>,
}

/// A new event, whose id is `id` from then on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub calendar: CalendarId,
    pub id: Id,
    pub event: Event,
}

/// Changes an event. `seen` is the [`EventView::version`] the asker saw: if
/// it is not the last any more, they are refused with `changed`, and read
/// the event again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub calendar: CalendarId,
    pub id: Id,
    pub event: Id,
    pub seen: Id,
    pub to: To,
}

/// What an event is changed to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum To {
    /// All its times.
    All { now: Event },
    /// The one time.
    One { on: Date, now: What },
    /// That time and all after it, which are an event of their own from then
    /// on. Its id is the request's. Not from the first: that is all of it.
    From { on: Date, now: Event },
}

/// Calls an event off, or some of its times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cancel {
    pub calendar: CalendarId,
    pub id: Id,
    pub event: Id,
    pub seen: Id,
    pub which: Which,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Which {
    All {},
    One { on: Date },
    From { on: Date },
}

/// The asker, who is invited, comes or does not: to all its times, or to the
/// one `on`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub calendar: CalendarId,
    pub id: Id,
    pub event: Id,
    pub seen: Id,
    #[serde(default)]
    pub on: Option<Date>,
    pub answer: Reply,
}

/// What became of an event that was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// The event as it is now, at all its times; the later one of the two,
    /// if it was changed from some time on. None if it is no more.
    pub event: Option<EventView>,
}

/// The asker's calendars as they change, from now on or from the [`Told`]
/// whose cursor is `after`.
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
/// long. It says nothing when an event is about to begin: whoever shows a
/// calendar has its times, and their reminders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Told {
    /// The first: whatever changes after this is told.
    Ready { cursor: Cursor },
    Changed {
        /// What is on these is not as it was.
        calendars: Vec<CalendarId>,
        /// Nor is what [`List`] answers.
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
