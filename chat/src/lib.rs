//! Chat between dots: one to one and in groups, a person or an agent alike.
//!
//! This crate is chat's contract ([`api`]), its rules ([`conversation`]) and
//! the two put together over a log ([`Chat`]). It does not know what a
//! household or an organisation is, how a request arrives or where a log is
//! kept: its host says who is asking, whom they may reach ([`Directory`]),
//! and keeps the logs ([`Store`]) and the files ([`Files`]).
//!
//! **The log is the truth.** A conversation is a numbered log of [`Entry`]s,
//! only ever appended to; an edit, a recall and a new member are later
//! entries. [`Conversation`] is that log folded, and whatever else is shown
//! (threads, unread counts, who is in it) is worked out from it.
//!
//! **Any number of writers.** An append carries no condition on what came
//! before it, so an entry that was allowed when it was sent may no longer be
//! when it is written: an edit, after a recall that got there first. The
//! order in the log decides. [`Conversation::apply`] refuses such an entry
//! and changes nothing, and since the rules look only at the log, everyone
//! who folds it leaves out the same ones.

pub mod api;
pub mod blocks;
pub mod chat;
pub mod conversation;
pub mod entry;
pub mod fault;
pub mod files;
pub mod id;

pub use blocks::Block;
pub use chat::{Chat, Directory};
pub use conversation::{Conversation, Message, Page};
pub use entry::{Entry, Fact};
pub use fault::{Code, Fault};
pub use files::Files;
pub use id::{ConversationId, Dot, FileId, MessageId};
pub use kuri_dot_log::store::{self, Store, StoreError};
