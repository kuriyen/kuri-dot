//! Notes of dots: text, and lists of things to do.
//!
//! This crate is their contract ([`api`]), their rules ([`note`]) and the two
//! put together over logs ([`Notes`]). Like chat and calendars, it does not
//! know what a household or an organisation is, how a request arrives or
//! where a log is kept.
//!
//! **The log is the truth**, as it is for chat. A note is a numbered log of
//! [`Entry`]s, only ever appended to, and [`Note`] is that log folded. What a
//! note said before, and a note that is deleted, stay in the log; no answer
//! shows them.

pub mod api;
pub mod entry;
pub mod fault;
pub mod id;
pub mod note;
pub mod notes;

pub use entry::{Entry, Fact, New, To, What};
pub use fault::{Code, Fault};
pub use id::NoteId;
pub use kuri_dot_log::{Directory, Dot, Id, Store, StoreError};
pub use note::Note;
pub use notes::Notes;
