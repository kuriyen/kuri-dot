//! One entry of a conversation's log.

use serde::{Deserialize, Serialize};

use crate::blocks::Block;
use crate::id::{Dot, MessageId};

/// What a conversation's log holds under one number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The writer's own name for it. For [`Fact::Said`] it is the message's
    /// id from then on.
    pub id: MessageId,
    /// Who wrote it, as the host proved them to be. Never taken from what a
    /// request says of itself.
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
/// A program that does not know a fact, or a block in one, cannot read the
/// conversation it is in from there on, and sets it aside. So once there are
/// logs, a new one is a new layout for whoever keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fact", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fact {
    /// The conversation begins, between its writer and `with`, and no one
    /// else ever. Always the first entry of its log.
    Direct { with: Dot },
    /// The conversation begins, as a group of its writer and `members`.
    /// Always the first entry of its log.
    Group {
        name: String,
        description: String,
        members: Vec<Dot>,
    },
    /// These dots are in the group from here on.
    Added { members: Vec<Dot> },
    /// These dots are no longer in the group from here on: its writer, who
    /// leaves, or others.
    Removed {
        members: Vec<Dot>,
        /// Those of them the host said are no more, as this was written.
        /// Anyone in the group may take them out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        gone: Vec<Dot>,
    },
    /// A message, in answer to `reply_to` if that is given.
    Said {
        blocks: Vec<Block>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<MessageId>,
    },
    /// The message says this instead.
    Edited {
        message: MessageId,
        blocks: Vec<Block>,
    },
    /// The message is taken back: that it was there is still shown, what it
    /// said is not.
    Recalled { message: MessageId },
    /// The writer answers the message with `emoji`, or no longer does.
    Reacted {
        message: MessageId,
        emoji: String,
        on: bool,
    },
}
