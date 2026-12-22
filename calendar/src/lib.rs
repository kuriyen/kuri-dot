//! Calendars of dots.
//!
//! So far this is time alone: when something is ([`When`]), how it repeats
//! ([`Repeat`]), and which days of someone's it falls on.

pub mod when;

pub use when::{Bad, Days, Every, MonthOn, Repeat, Span, Until, When};
