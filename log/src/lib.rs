//! What chat, calendars and notes are all made of: numbered logs that a host
//! keeps ([`Store`]) and each folds for itself ([`Logs`]), written by dots
//! ([`Dot`]) who name what they write ([`Id`]) and may be with those their
//! host says ([`Directory`]), and refusals all made the same ([`faults!`]).

mod digest;
pub mod directory;
mod fault;
pub mod folded;
pub mod id;
pub mod store;

pub use digest::digest;
pub use directory::Directory;
pub use folded::{Fold, Logs};
pub use id::{BadId, Dot, Id};
pub use store::{Store, StoreError};
