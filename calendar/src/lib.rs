//! Calendars of dots.
//!
//! So far this is a calendar's rules ([`calendar`]): when something is
//! ([`When`]) and how it repeats ([`Repeat`]), who is invited and what they
//! answer, and who sees what of it.
//!
//! **The log is the truth**, as it is for chat. A calendar is a numbered log
//! of [`Entry`]s, only ever appended to, and [`Calendar`] is that log folded.
//! What is cancelled, and a calendar that is dropped, stay in the log.
//!
//! **No instant is in the log.** What the log holds is dates, times of day
//! and the names of time zones. Folding it asks nothing of the zones' rules,
//! so programs with older and newer ones fold it alike; only the instants
//! they answer with differ, until both have the newer.

pub mod calendar;
pub mod entry;
pub mod fault;
pub mod when;

pub use calendar::{Calendar, Kept, Sight, Time};
pub use entry::{Entry, Event, Fact, Level, Reply, What, With};
pub use fault::{Code, Fault};
pub use kuri_dot_log::{Dot, Id};
pub use when::{Bad, Days, Every, MonthOn, Repeat, Span, Until, When, Zones};
