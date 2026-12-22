//! What chat and calendars are both made of: numbered logs that a host
//! keeps ([`Store`]), written by dots ([`Dot`]) who name what they write
//! ([`Id`]), and refusals all made the same ([`faults!`]).

mod fault;
pub mod id;
pub mod store;

pub use id::{BadId, Dot, Id};
pub use store::{Store, StoreError};
