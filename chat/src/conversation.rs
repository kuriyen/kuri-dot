//! A conversation: its log folded, and the rules an entry is held to.
//!
//! - Only those in a conversation write to it or read it. To anyone else it
//!   is not found.
//! - A direct conversation is between two dots and stays so; a dot may have
//!   one with itself.
//! - Someone added to a group sees it from the entry that added them on,
//!   and nothing from before.
//! - Anyone leaves a group. Its keeper takes others out: whoever made it,
//!   and once they have left, whoever has been in it the longest. Someone
//!   who is out is as someone who was never in, and if they are added again
//!   they see it from that entry on. What they said stays.
//! - A tree of replies is one thread, named by the message at its root,
//!   whichever message of the tree is answered.
//! - A message is edited or recalled by whoever wrote it. Once recalled it
//!   is not edited, and it can still be answered: the answers were said.
//! - Anyone in it reacts to a message, once with each emoji, and takes that
//!   back. A recall takes a message's reactions with its words, and its
//!   files.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::blocks::{self, Block, Bytes, Mentions};
use crate::entry::{Entry, Fact};
use crate::fault::{Code, Fault};
use crate::id::{Dot, MessageId};

/// The most dots in one conversation.
pub const MAX_MEMBERS: usize = 500;

/// How often one message may be edited.
pub const MAX_EDITS: u32 = 20;

/// How many different reactions one message may have.
pub const MAX_REACTIONS: usize = 20;

/// The most messages that are counted as unread: this many, or more.
pub const MAX_UNREAD: usize = 1000;

/// The longest name of a group, and the longest description, in characters.
pub const MAX_NAME: usize = 100;
pub const MAX_DESCRIPTION: usize = 1000;

/// A conversation as its log says up to some number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    /// What a group is called; `None` for a direct conversation.
    group: Option<Group>,
    made_by: Dot,
    made_at: u64,
    /// Who is in it, each with the first number they see.
    members: BTreeMap<Dot, u64>,
    /// In the log's order, so by number. There may be a great many, and all
    /// are held: hence what most have nothing of is in [`Rest`].
    messages: Vec<Message>,
    /// Each thread's messages in the log's order, its root among them.
    threads: BTreeMap<MessageId, BTreeSet<u64>>,
    /// The number of every entry of the log, by its writer's name for it.
    written: HashMap<MessageId, u64>,
    /// Why those that were left out were, by number.
    refused: BTreeMap<u64, Fault>,
    newest: u64,
}

/// What became of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub number: u64,
    /// Why it was left out, if it was.
    pub refused: Option<Fault>,
}

/// What a group is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub description: String,
}

/// What is known of a message without its words, which stay in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: MessageId,
    /// Its number in the log.
    pub number: u64,
    pub by: Dot,
    pub at: u64,
    pub reply_to: Option<MessageId>,
    /// The thread it is in: the id of the message at the root of its tree.
    /// `None` for a message that answers nothing.
    pub thread: Option<MessageId>,
    /// The number of the entry that holds its words now, its own or its
    /// last edit's; `None` once it is recalled.
    pub words: Option<u64>,
    /// None for a message that has nothing of it.
    rest: Option<Box<Rest>>,
}

/// What few messages have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rest {
    pub mentions: Mentions,
    /// The files it has now.
    pub files: BTreeSet<Bytes>,
    pub edits: u32,
    /// When it was last edited.
    pub edited_at: Option<u64>,
    /// In the order they were first used, none without a dot.
    pub reactions: Vec<Reaction>,
}

/// What a message has that has nothing of it.
static NOTHING: Rest = Rest {
    mentions: Mentions {
        dots: Vec::new(),
        all: false,
    },
    files: BTreeSet::new(),
    edits: 0,
    edited_at: None,
    reactions: Vec::new(),
};

/// Who reacted to a message with one emoji.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    /// Each once, the first first.
    pub by: Vec<Dot>,
}

impl Message {
    pub fn recalled(&self) -> bool {
        self.words.is_none()
    }

    /// What it has besides that few messages have.
    pub fn rest(&self) -> &Rest {
        self.rest.as_deref().unwrap_or(&NOTHING)
    }

    /// Changes that.
    fn with_rest(&mut self, change: impl FnOnce(&mut Rest)) {
        let mut rest = self.rest.take().unwrap_or_default();
        change(&mut rest);
        self.rest = (*rest != NOTHING).then_some(rest);
    }

    /// Whether `dot` reacts to it with `emoji`.
    pub fn reacts(&self, dot: &Dot, emoji: &str) -> bool {
        self.rest()
            .reactions
            .iter()
            .any(|r| r.emoji == emoji && r.by.contains(dot))
    }
}

impl Rest {
    fn react(&mut self, dot: &Dot, emoji: &str, on: bool) {
        let there = self.reactions.iter().position(|r| r.emoji == emoji);
        match (there, on) {
            (Some(n), true) if !self.reactions[n].by.contains(dot) => {
                self.reactions[n].by.push(dot.clone());
            }
            (None, true) => self.reactions.push(Reaction {
                emoji: emoji.to_owned(),
                by: vec![dot.clone()],
            }),
            (Some(n), false) => {
                self.reactions[n].by.retain(|by| by != dot);
                if self.reactions[n].by.is_empty() {
                    self.reactions.remove(n);
                }
            }
            _ => {}
        }
    }
}

/// Which messages to list. Either way they come oldest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The newest there are.
    Newest,
    /// The newest of those before this number.
    Before(u64),
    /// The oldest of those after this number.
    After(u64),
}

impl Conversation {
    /// The conversation its log's first entry, numbered `number`, begins.
    pub fn begin(number: u64, entry: &Entry) -> Result<Conversation, Fault> {
        let (group, others) = match &entry.fact {
            Fact::Direct { with } => (None, std::slice::from_ref(with)),
            Fact::Group {
                name,
                description,
                members,
            } => {
                check_group(name, description)?;
                let group = Group {
                    name: name.clone(),
                    description: description.clone(),
                };
                (Some(group), members.as_slice())
            }
            _ => {
                return Err(Fault::new(
                    Code::NotFound,
                    "a conversation begins before anything is said in it",
                ));
            }
        };
        let members: BTreeMap<Dot, u64> = others
            .iter()
            .chain([&entry.by])
            .map(|dot| (dot.clone(), number))
            .collect();
        check_count(members.len())?;
        Ok(Conversation {
            group,
            made_by: entry.by.clone(),
            made_at: entry.at,
            members,
            messages: Vec::new(),
            threads: BTreeMap::new(),
            written: HashMap::from([(entry.id.clone(), number)]),
            refused: BTreeMap::new(),
            newest: number,
        })
    }

    /// Whether `entry` would be allowed now. An entry is checked before it
    /// is written, so that hardly any is ever refused in the log.
    pub fn check(&self, entry: &Entry) -> Result<(), Fault> {
        let since = self.since(&entry.by)?;
        // A log has one entry of a name, whatever it says: a message is found
        // by its own.
        if self.written.contains_key(&entry.id) {
            return Err(Fault::new(
                Code::Conflict,
                format!("{} was used already", entry.id),
            ));
        }
        match &entry.fact {
            Fact::Direct { .. } | Fact::Group { .. } => Err(Fault::new(
                Code::Conflict,
                "the conversation has begun already",
            )),
            Fact::Added { members } => {
                if self.group.is_none() {
                    return Err(Fault::new(
                        Code::Direct,
                        "a direct conversation is between two; make a group",
                    ));
                }
                let new: BTreeSet<&Dot> = members
                    .iter()
                    .filter(|dot| !self.members.contains_key(dot))
                    .collect();
                check_count(self.members.len() + new.len())
            }
            Fact::Removed { members, gone } => {
                if self.group.is_none() {
                    return Err(Fault::new(
                        Code::Direct,
                        "a direct conversation is between its two; neither leaves it",
                    ));
                }
                let others = members.iter().any(|dot| {
                    *dot != entry.by && !gone.contains(dot) && self.members.contains_key(dot)
                });
                if others && self.keeper() != Some(&entry.by) {
                    return Err(Fault::new(
                        Code::NotKeeper,
                        "only the group's keeper takes others out of it",
                    ));
                }
                Ok(())
            }
            Fact::Said { blocks, reply_to } => {
                if let Some(to) = reply_to {
                    self.seen(since, to)?;
                }
                self.check_blocks(blocks)
            }
            Fact::Edited { message, blocks } => {
                let message = self.own(&entry.by, since, message)?;
                if message.rest().edits >= MAX_EDITS {
                    return Err(Fault::new(
                        Code::TooManyEdits,
                        format!("{} was edited {MAX_EDITS} times", message.id),
                    ));
                }
                self.check_blocks(blocks)
            }
            Fact::Recalled { message } => self.own(&entry.by, since, message).map(|_| ()),
            Fact::Reacted { message, emoji, on } => {
                let message = self.seen(since, message)?;
                if message.recalled() {
                    return Err(recalled(&message.id));
                }
                blocks::check_emoji(emoji)?;
                let reactions = &message.rest().reactions;
                let new = *on && !reactions.iter().any(|r| r.emoji == *emoji);
                if new && reactions.len() >= MAX_REACTIONS {
                    return Err(Fault::new(
                        Code::TooManyReactions,
                        format!("{} has {MAX_REACTIONS} different ones", message.id),
                    ));
                }
                Ok(())
            }
        }
    }

    /// Makes the change `entry` says, written as `number`, if it is allowed
    /// where it stands. If not, only the newest number changes: the log
    /// holds the entry, and everyone who folds the log leaves it out.
    pub fn apply(&mut self, number: u64, entry: &Entry) -> Result<(), Fault> {
        debug_assert!(number > self.newest);
        self.newest = number;
        let checked = self.check(entry);
        // A second of the name was refused: the name is the first's.
        self.written.entry(entry.id.clone()).or_insert(number);
        if let Err(fault) = &checked {
            self.refused.insert(number, fault.clone());
        }
        checked?;
        match &entry.fact {
            Fact::Direct { .. } | Fact::Group { .. } => {
                unreachable!("refused by check: a conversation begins once")
            }
            Fact::Added { members } => {
                for dot in members {
                    self.members.entry(dot.clone()).or_insert(number);
                }
            }
            Fact::Removed { members, .. } => {
                for dot in members {
                    self.members.remove(dot);
                }
            }
            Fact::Said { blocks, reply_to } => {
                let root = reply_to.as_ref().map(|to| {
                    let to = self.named(to).expect("checked");
                    match &to.thread {
                        Some(root) => self.named(root).expect("a thread has its root"),
                        None => to,
                    }
                });
                let root = root.map(|root| (root.id.clone(), root.number));
                if let Some((root, first)) = &root {
                    self.threads
                        .entry(root.clone())
                        .or_insert_with(|| BTreeSet::from([*first]))
                        .insert(number);
                }
                // The very same ones for all they say, which are kept once.
                let (by, _) = self.members.get_key_value(&entry.by).expect("checked");
                let (id, _) = self.written.get_key_value(&entry.id).expect("just put");
                let mut message = Message {
                    id: id.clone(),
                    number,
                    by: by.clone(),
                    at: entry.at,
                    reply_to: reply_to.clone(),
                    thread: root.map(|(id, _)| id),
                    words: Some(number),
                    rest: None,
                };
                message.with_rest(|rest| {
                    rest.mentions = Mentions::of(blocks);
                    rest.files = blocks::files(blocks);
                });
                self.messages.push(message);
            }
            Fact::Edited { message, blocks } => {
                let message = self.named_mut(message).expect("checked");
                message.words = Some(number);
                message.with_rest(|rest| {
                    rest.mentions = Mentions::of(blocks);
                    rest.files = blocks::files(blocks);
                    rest.edits += 1;
                    rest.edited_at = Some(entry.at);
                });
            }
            Fact::Recalled { message } => {
                let message = self.named_mut(message).expect("checked");
                message.words = None;
                message.with_rest(|rest| {
                    rest.mentions = Mentions::default();
                    rest.files = BTreeSet::new();
                    rest.reactions = Vec::new();
                });
            }
            Fact::Reacted { message, emoji, on } => {
                let message = self.named_mut(message).expect("checked");
                message.with_rest(|rest| rest.react(&entry.by, emoji, *on));
            }
        }
        Ok(())
    }

    /// What the group is called; `None` for a direct conversation.
    pub fn group(&self) -> Option<&Group> {
        self.group.as_ref()
    }

    pub fn made_by(&self) -> &Dot {
        &self.made_by
    }

    pub fn made_at(&self) -> u64 {
        self.made_at
    }

    /// Who is in it.
    pub fn members(&self) -> impl ExactSizeIterator<Item = &Dot> {
        self.members.keys()
    }

    /// Who takes others out of the group: of those in it the longest, its
    /// maker, or else the first by id. `None` for a direct conversation, and
    /// for a group everyone has left.
    pub fn keeper(&self) -> Option<&Dot> {
        self.group.as_ref()?;
        self.members
            .iter()
            .min_by_key(|(dot, since)| (**since, **dot != self.made_by))
            .map(|(dot, _)| dot)
    }

    /// The newest number folded, an entry left out included.
    pub fn newest(&self) -> u64 {
        self.newest
    }

    /// What became of the entry its writer named `id`, if there is one.
    pub fn written(&self, id: &MessageId) -> Option<Written> {
        let number = *self.written.get(id)?;
        Some(Written {
            number,
            refused: self.refused.get(&number).cloned(),
        })
    }

    /// Where the message numbered `number` is, or the first after it.
    fn at(&self, number: u64) -> usize {
        self.messages.partition_point(|m| m.number < number)
    }

    /// The message `number` is the number of.
    fn numbered(&self, number: u64) -> Option<&Message> {
        self.messages
            .get(self.at(number))
            .filter(|m| m.number == number)
    }

    /// The message of that name, whoever sees it.
    pub(crate) fn named(&self, id: &MessageId) -> Option<&Message> {
        self.numbered(*self.written.get(id)?)
    }

    fn named_mut(&mut self, id: &MessageId) -> Option<&mut Message> {
        let number = *self.written.get(id)?;
        let at = self.at(number);
        self.messages.get_mut(at).filter(|m| m.number == number)
    }

    /// Whether `reader` sees what the log holds under `number`.
    pub fn sees(&self, reader: &Dot, number: u64) -> bool {
        self.members
            .get(reader)
            .is_some_and(|&since| number >= since)
    }

    /// The message, if `reader` sees it.
    pub fn message(&self, reader: &Dot, id: &MessageId) -> Result<&Message, Fault> {
        self.seen(self.since(reader)?, id)
    }

    /// The files of every message as it is now.
    pub fn files(&self) -> impl Iterator<Item = &Bytes> {
        self.messages.iter().flat_map(|m| &m.rest().files)
    }

    /// The last message `reader` sees, which is when it was last active.
    pub fn last(&self, reader: &Dot) -> Result<Option<&Message>, Fault> {
        Ok(self.list(reader, None, Page::Newest, 1)?.pop())
    }

    /// Up to `limit` of the messages `reader` sees, oldest first: of the
    /// whole conversation, or of the thread that the message `thread` is in.
    pub fn list(
        &self,
        reader: &Dot,
        thread: Option<&MessageId>,
        page: Page,
        limit: usize,
    ) -> Result<Vec<&Message>, Fault> {
        let since = self.since(reader)?;
        // From one number on, and up to another that is left out.
        let (from, to) = match page {
            Page::Newest => (since, u64::MAX),
            Page::Before(number) => (since, number),
            Page::After(number) => (since.max(number.saturating_add(1)), u64::MAX),
        };
        if from >= to {
            return Ok(Vec::new());
        }
        let onward = matches!(page, Page::After(_));
        let Some(id) = thread else {
            let found = &self.messages[self.at(from)..self.at(to)];
            let found = match found.len().saturating_sub(limit) {
                0 => found,
                _ if onward => &found[..limit],
                over => &found[over..],
            };
            return Ok(found.iter().collect());
        };
        let message = self.seen(since, id)?;
        let Some(numbers) = self.threads.get(message.thread.as_ref().unwrap_or(id)) else {
            return Ok(Vec::new());
        };
        let numbers = numbers.range(from..to).copied();
        let numbers: Vec<u64> = if onward {
            numbers.take(limit).collect()
        } else {
            let mut last: Vec<u64> = numbers.rev().take(limit).collect();
            last.reverse();
            last
        };
        let there = |number| self.numbered(number).expect("a thread is of messages");
        Ok(numbers.into_iter().map(there).collect())
    }

    /// What `message` answers, if `reader` sees that.
    pub fn answers<'a>(&self, reader: &Dot, message: &'a Message) -> Option<&'a MessageId> {
        let to = message.reply_to.as_ref()?;
        self.message(reader, to).is_ok().then_some(to)
    }

    /// The thread `message` is in, as `reader` sees it: named by its first
    /// message, or for someone who joined later by the first they see, which
    /// to them answers nothing. They are not told that there was another.
    pub fn thread(&self, reader: &Dot, message: &Message) -> Option<&MessageId> {
        let since = self.members.get(reader)?;
        let numbers = &self.threads[message.thread.as_ref()?];
        let first = numbers.range(since..).next()?;
        let first = self.numbered(*first).expect("a thread is of messages");
        (first.number != message.number).then_some(&first.id)
    }

    /// How many messages after `read` `reader` has yet to see: others', and
    /// not those taken back. At most [`MAX_UNREAD`]: everyone who follows
    /// has it counted at every message, however long nobody has read.
    pub fn unread(&self, reader: &Dot, read: u64) -> Result<usize, Fault> {
        let since = self.since(reader)?;
        let after = self.at(since.max(read.saturating_add(1)));
        let messages = self.messages[after..].iter();
        let unread = messages.filter(|m| m.by != *reader && !m.recalled());
        Ok(unread.take(MAX_UNREAD).count())
    }

    /// The first number `dot` sees; not found if they are not in here.
    pub(crate) fn since(&self, dot: &Dot) -> Result<u64, Fault> {
        self.members
            .get(dot)
            .copied()
            .ok_or_else(|| Fault::new(Code::NotFound, "no such conversation"))
    }

    /// The message, if someone who sees from `since` on sees it.
    fn seen(&self, since: u64, id: &MessageId) -> Result<&Message, Fault> {
        self.named(id)
            .filter(|message| message.number >= since)
            .ok_or_else(|| Fault::new(Code::NotFound, format!("no message {id}")))
    }

    /// The message, if it is `dot`'s and was not recalled.
    fn own(&self, dot: &Dot, since: u64, id: &MessageId) -> Result<&Message, Fault> {
        let message = self.seen(since, id)?;
        if message.by != *dot {
            return Err(Fault::new(
                Code::NotYours,
                format!("{id} is another's message"),
            ));
        }
        if message.recalled() {
            return Err(recalled(id));
        }
        Ok(message)
    }

    fn check_blocks(&self, blocks: &[Block]) -> Result<(), Fault> {
        blocks::check(blocks)?;
        match Mentions::of(blocks)
            .dots
            .iter()
            .find(|dot| !self.members.contains_key(dot))
        {
            None => Ok(()),
            Some(dot) => Err(Fault::new(
                Code::BadContent,
                format!("{dot} is not in the conversation, so cannot be mentioned"),
            )),
        }
    }
}

fn recalled(id: &MessageId) -> Fault {
    Fault::new(Code::Recalled, format!("{id} was recalled"))
}

fn check_count(members: usize) -> Result<(), Fault> {
    if members > MAX_MEMBERS {
        return Err(Fault::new(
            Code::TooManyMembers,
            format!("{members} members, over {MAX_MEMBERS}"),
        ));
    }
    Ok(())
}

fn check_group(name: &str, description: &str) -> Result<(), Fault> {
    let bad = |why: String| Err(Fault::new(Code::BadContent, why));
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return bad("a group has a name, on one line".into());
    }
    if name.chars().count() > MAX_NAME {
        return bad(format!("the name is over {MAX_NAME} characters"));
    }
    if description.chars().count() > MAX_DESCRIPTION {
        return bad(format!(
            "the description is over {MAX_DESCRIPTION} characters"
        ));
    }
    Ok(())
}
