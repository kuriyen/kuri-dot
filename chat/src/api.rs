//! What is asked of chat and what it answers, whatever carries it.
//!
//! No log and no number shows here: a conversation may one day be written in
//! two homes at once, each with a log of its own. A message is named by its
//! id, and a place in a list by a [`Cursor`].

use serde::{Deserialize, Serialize};

use crate::blocks::{Block, Mentions};
use crate::fault::Fault;
use crate::id::{ConversationId, Dot, FileId, MessageId};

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

/// Takes `members` out of a group: the asker, who leaves, or others, if the
/// asker is its keeper. Anyone in it may take out those the host no longer
/// has. Those not in it stay out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub members: Vec<Dot>,
}

/// What a group is once someone is out of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    /// None if the asker left.
    pub conversation: Option<ConversationView>,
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
    /// A message in the thread, as [`MessageView::thread`] names it.
    #[serde(default)]
    pub thread: Option<MessageId>,
    #[serde(default)]
    pub before: Option<Cursor>,
    #[serde(default)]
    pub after: Option<Cursor>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// What has changed in a conversation since a [`ConversationView::place`],
/// or since the last answer to this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub conversation: ConversationId,
    pub after: Cursor,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The asker's conversations as they change, from now on or from the
/// [`Event`] whose cursor is `after`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    #[serde(default)]
    pub after: Option<Cursor>,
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

/// Sends a file of `size` bytes to a conversation, for a message to have
/// once it is there. The asker sends the bytes and ends their side, and is
/// answered with one [`Uploaded`].
///
/// Sent again, it is the same file. One that no message has a day later is
/// removed, and so is one whose message was recalled, or edited to be
/// without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub conversation: ConversationId,
    pub size: u64,
}

/// What became of an [`Upload`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Uploaded {
    /// It is there, as a message names it.
    Kept { file: FileId, size: u64 },
    /// It is not.
    Refused { error: Refusal },
}

/// A fault, where it is not what a call failed with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// One of [`Code`](crate::fault::Code)'s names, or one from later.
    pub code: String,
    /// For people.
    pub detail: String,
}

impl From<Fault> for Uploaded {
    fn from(Fault { code, detail }: Fault) -> Uploaded {
        Uploaded::Refused {
            error: Refusal {
                code: code.to_string(),
                detail,
            },
        }
    }
}

/// Fetches a file `message` has, a preview too, from the byte `offset` on.
/// The answer is the bytes and the end.
///
/// A stream that was cut off may end as if it were whole: whoever fetches
/// counts the bytes, and asks again from where they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    pub conversation: ConversationId,
    pub message: MessageId,
    pub file: FileId,
    #[serde(default)]
    pub offset: u64,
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

/// Reacts to `message` with `emoji`, or with `on` false no longer does. It
/// may be so already.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct React {
    pub conversation: ConversationId,
    pub id: MessageId,
    pub message: MessageId,
    pub emoji: String,
    pub on: bool,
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
    /// Who may take others out of a group; none for a direct conversation.
    pub keeper: Option<Dot>,
    /// In Unix milliseconds, as every time here.
    pub made_at: u64,
    pub last: Option<MessageView>,
    /// How many messages of others' the asker has not read, and at the most
    /// [`MAX_UNREAD`](crate::conversation::MAX_UNREAD): that many or more.
    pub unread: u64,
    /// Where the conversation is now: give it to [`Changes`] for what is new
    /// in it after this. The same as before means that no message is.
    pub place: Cursor,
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
    /// None also if the asker joined after what it answers was said.
    pub reply_to: Option<MessageId>,
    /// The thread it is in, by the first message of it that the asker sees;
    /// none for that one, and for a message that answers nothing.
    pub thread: Option<MessageId>,
    pub edits: u32,
    pub edited_at: Option<u64>,
    pub recalled: bool,
    /// In the order they were first used.
    pub reactions: Vec<ReactionView>,
}

/// The reactions to a message with one emoji.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionView {
    pub emoji: String,
    pub count: u64,
    /// Whether the asker is among them.
    pub mine: bool,
    /// The first of them, [`MAX_NAMED`](crate::chat::MAX_NAMED) at most.
    pub by: Vec<Dot>,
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

/// The messages said, edited, recalled or reacted to since a place, each once and as it
/// reads now, in the order they were first touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    pub messages: Vec<MessageView>,
    /// Give it as `after` for what comes after these.
    pub after: Cursor,
    /// Whether there is more after these already.
    pub more: bool,
}

/// What someone who follows is told. More kinds may come: one that is not
/// known is passed over.
///
/// It tells of state and not of what happened: a conversation that changed
/// ten times while nobody listened is told of once, as it is now. So nothing
/// has to be kept for those who are away, and nobody is away too long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The first: whatever changes after this is told.
    Ready { cursor: Cursor },
    /// Something was said, edited, recalled or reacted to in it, someone joined it (the
    /// asker, perhaps), or the asker read on in it on another device. It may
    /// be told again unchanged.
    Conversation {
        conversation: Box<ConversationView>,
        /// Give it to [`Follow`] to go on after this one.
        cursor: Cursor,
    },
    /// The asker is no longer in it, and may ask nothing more about it.
    Left {
        conversation: ConversationId,
        cursor: Cursor,
    },
    /// Nothing, but whoever listens knows that it still would be told.
    Heartbeat {},
    /// The last, when it ends for a reason: a [`Fault`], as it
    /// prints.
    End { fault: String },
}
