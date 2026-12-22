//! What is asked of chat and what it answers, whatever carries it.
//!
//! No log and no number shows here: a conversation may one day be written in
//! two homes at once, each with a log of its own. A message is named by its
//! id, and a place in a list by a [`Cursor`].

use serde::{Deserialize, Serialize};

use crate::blocks::{Block, Mentions};
use crate::id::{ConversationId, Dot, MessageId};

/// A place in a list, given back as it came. What it says is chat's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Cursor(pub String);

/// The direct conversation with `with`, begun if there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Direct {
    pub with: Dot,
}

/// A new group of the asker and `members`. `id` names the request: sent
/// again, it is the same group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: MessageId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub members: Vec<Dot>,
}

/// Adds `members` to a group. Those there already stay as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub members: Vec<Dot>,
}

/// One conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Get {
    pub conversation: ConversationId,
}

/// The asker's conversations, the last active first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    #[serde(default)]
    pub after: Option<Cursor>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// A page of a conversation's messages, or of one thread's: the newest, or
/// those `before` or `after` a cursor. At most one of the two is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Messages {
    pub conversation: ConversationId,
    /// The message at the thread's root.
    #[serde(default)]
    pub thread: Option<MessageId>,
    #[serde(default)]
    pub before: Option<Cursor>,
    #[serde(default)]
    pub after: Option<Cursor>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Says something. `id` is the message's from then on; sent again with the
/// same words, it is said once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Say {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub reply_to: Option<MessageId>,
}

/// Puts `blocks` in place of what `message` says. `id` names this edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub message: MessageId,
    pub blocks: Vec<Block>,
}

/// Takes `message` back. `id` names this recall.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recall {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub message: MessageId,
}

/// The asker has read up to `message`. It never goes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    pub conversation: ConversationId,
    pub message: MessageId,
}

/// A conversation, as one of its dots sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationView {
    pub id: ConversationId,
    pub kind: Kind,
    /// A group's; empty for a direct conversation, which is called after
    /// whoever the other one is.
    pub name: String,
    pub description: String,
    pub members: Vec<Dot>,
    pub made_by: Dot,
    /// In Unix milliseconds, as every time here.
    pub made_at: u64,
    pub last: Option<MessageView>,
    /// How many messages of others' the asker has not read.
    pub unread: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Direct,
    Group,
}

/// A message, as it reads now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageView {
    pub id: MessageId,
    pub conversation: ConversationId,
    pub by: Dot,
    pub at: u64,
    /// Empty once it is recalled.
    pub blocks: Vec<Block>,
    pub mentions: Mentions,
    pub reply_to: Option<MessageId>,
    /// The thread it is in, by the message at its root; none for a message
    /// that answers nothing.
    pub thread: Option<MessageId>,
    pub edits: u32,
    pub edited_at: Option<u64>,
    pub recalled: bool,
}

/// Some of the asker's conversations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversations {
    pub conversations: Vec<ConversationView>,
    /// Where to go on; none at the end.
    pub next: Option<Cursor>,
}

/// Some messages, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePage {
    pub messages: Vec<MessageView>,
    /// Give it as `before` for the ones before these. None with no messages.
    pub before: Option<Cursor>,
    /// Give it as `after` for the ones after these, now or later. With no
    /// messages, the one that was asked with.
    pub after: Option<Cursor>,
}
