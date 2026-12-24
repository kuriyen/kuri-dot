//! Calendars of dots.
//!
//! This crate is their contract ([`api`]), their rules ([`calendar`]) and the
//! two put together over logs ([`Calendars`]). Like chat, it does not know
//! what a household or an organisation is, how a request arrives or where a
//! log is kept.
//!
//! **The log is the truth**, as it is for chat. A calendar is a numbered log
//! of [`Entry`]s, only ever appended to, and [`Calendar`] is that log folded.
//! What is cancelled, and a calendar that is deleted, stay in the log.
//!
//! **No instant is in the log.** What the log holds is dates, times of day
//! and the names of time zones. Folding it asks nothing of the zones' rules,
//! so programs with older and newer ones fold it alike; only the instants
//! they answer with differ, until both have the newer.

pub mod api;
pub mod calendar;
pub mod calendars;
pub mod entry;
pub mod fault;
pub mod id;
pub mod when;

pub use calendar::{Calendar, Kept, Sight, Time};
pub use calendars::{Calendars, Held};
pub use entry::{Entry, Event, Fact, Level, Reply, What, With};
pub use fault::{Code, Fault};
pub use id::CalendarId;
pub use kuri_dot_log::{Directory, Dot, Id, Store, StoreError};
pub use when::{Bad, Days, Every, MonthOn, Repeat, Span, Until, When, Zones};
