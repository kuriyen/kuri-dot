//! Chat over a [`Store`]: what is asked, checked against the rules, written
//! to a log, and answered from the log.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::api::{
    Add, Changed, Changes, ConversationView, Conversations, Cursor, Direct, Download, Edit, Event,
    Get, Group, Kind, List, MessagePage, MessageView, Messages, React, ReactionView, Read, Recall,
    Remove, Removed, Say, Upload,
};
use crate::blocks::{self, Block, Bytes, MAX_FILE};
use crate::conversation::{Conversation, Message, Page, Written};
use crate::entry::{Entry, Fact};
use crate::fault::{Code, Fault};
use crate::files::Files;
use crate::id::{ConversationId, Dot, FileId, MessageId};
use crate::store::{Answer, Change, Row, Store, StoreError};

/// The most messages, or conversations, in one answer, and how many if the
/// asker does not say.
pub const MAX_PAGE: usize = 100;
const PAGE: usize = 50;

/// The most bytes of messages or conversations in one answer, as JSON. What
/// would go over it waits for the next page; one alone always fits, being
/// smaller than this by the rules. A transport's frame must hold it.
pub const MAX_ANSWER: usize = 512 * 1024;

/// The most dots a reaction names in an answer. Its count is of them all.
pub const MAX_NAMED: usize = 10;

/// How much is read from the store at a time.
const ROWS: usize = 500;

/// How many messages' words are read at a time, each up to
/// [`crate::blocks::MAX_BYTES`].
const WORDS: usize = 25;

/// The entry that begins a direct conversation, whichever of its two dots
/// begins it: its id is this, so of two that begin it at once one is written.
const BEGIN: &str = "begin";

/// Whom a dot may be in a conversation with. The host's to say.
pub trait Directory: Send + Sync {
    /// Two dots that may not be in one conversation, if there are any once
    /// `new` join `there`: one of `new`, and one of either. Nobody may be
    /// with a new one that does not exist, or no longer does. One of `there`
    /// that is gone since keeps nobody out: a group outlives its members.
    ///
    /// Asked when a group is made or grows, and again at everything said: in
    /// a direct conversation of the other, in a group of whoever says it. So
    /// one whose leave is taken away says nothing more to those they are kept
    /// from, and the others in a group go on.
    /// No dot is in both lists, nor twice in one; `new` may be empty.
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a>;

    /// Those of `dots` that are no more: not kept from anyone, but not the
    /// host's any longer. Whoever is left in a group may take them out.
    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>>;
}

/// What a [`Directory`] answers with.
pub type Apart<'a> =
    Pin<Box<dyn Future<Output = Result<Option<(Dot, Dot)>, StoreError>> + Send + 'a>>;

/// Chat, for a host that has proved who is asking: the `me` of every method
/// is never something a request says of itself.
pub struct Chat {
    store: Arc<dyn Store>,
    files: Arc<dyn Files>,
    directory: Arc<dyn Directory>,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    /// Every log folded, brought up to the store's newest change at each
    /// request. A store may have other writers than this one.
    ///
    /// Held to work something out and never while the store is asked, so
    /// that nobody waits here for a disk: what a message says is read after.
    folded: RwLock<Folded>,
    /// How many times folding has begun, and held while it is done, the last
    /// that ended well.
    begun: AtomicU64,
    ended: Mutex<u64>,
    /// Held by whoever says something with a file, from seeing that it is
    /// there until it is said, and alone by a sweep.
    saying: tokio::sync::RwLock<()>,
}

impl std::fmt::Debug for Chat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chat").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Folded {
    /// The store's newest change folded.
    change: u64,
    conversations: HashMap<ConversationId, Conversation>,
    /// Those whose log holds something that does not read, and why. They are
    /// set aside as far as they were folded: what comes after cannot be
    /// known, and nobody else's conversation is held up by it.
    broken: HashMap<ConversationId, Fault>,
    /// Each conversation's latest change.
    changed: HashMap<ConversationId, u64>,
    /// Which conversations a dot is in.
    of: HashMap<Dot, BTreeSet<ConversationId>>,
    /// Which a dot was in and is no longer, each with the change it was
    /// folded at: see [`ReadTo::change`].
    left: HashMap<Dot, BTreeMap<ConversationId, u64>>,
    marks: HashMap<Dot, Marks>,
}

/// How far a dot has read, folded from a log of its own.
#[derive(Default)]
struct Marks {
    newest: u64,
    read: BTreeMap<ConversationId, ReadTo>,
}

#[derive(Default)]
struct ReadTo {
    number: u64,
    /// The change it was folded at. The store tells only a log's latest, so
    /// after a start this may be later than the mark's own, never earlier:
    /// what it tells of is told again, and nothing is missed.
    change: u64,
}

/// What changed, for whoever follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updates {
    /// An [`Event::Conversation`] for each that changed, as it is now, and
    /// an [`Event::Left`], the first to change coming first.
    pub events: Vec<Event>,
    /// Where to go on after all of these.
    pub after: Cursor,
    /// Whether there are more after these already.
    pub more: bool,
}

/// An entry of a dot's own log: it has read `conversation` up to `number`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    conversation: ConversationId,
    number: u64,
}

const TALK: &str = "talk/";
const DOT: &str = "dot/";

fn talk(id: &ConversationId) -> String {
    format!("{TALK}{id}")
}

impl Chat {
    /// Chat over `store` and `files`, with `clock` for the time in Unix
    /// milliseconds.
    pub fn new(
        store: Arc<dyn Store>,
        files: Arc<dyn Files>,
        directory: Arc<dyn Directory>,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Chat {
        Chat {
            store,
            files,
            directory,
            clock: Box::new(clock),
            folded: RwLock::default(),
            begun: AtomicU64::new(0),
            ended: Mutex::default(),
            saying: tokio::sync::RwLock::default(),
        }
    }

    /// The direct conversation of `me` and another, begun if there is none.
    pub async fn direct(&self, me: &Dot, ask: Direct) -> Result<ConversationView, Fault> {
        let id = ConversationId::direct(me, &ask.with);
        self.follow().await?;
        let begun = self.folded().begun(&id)?;
        if !begun {
            self.together(me, [&ask.with]).await?;
            let entry = self.entry(BEGIN.parse()?, me, Fact::Direct { with: ask.with });
            Conversation::begin(1, &entry)?;
            self.append(&id, &entry).await?;
        }
        self.view(me, &id).await
    }

    /// Makes a group.
    pub async fn group(&self, me: &Dot, ask: Group) -> Result<ConversationView, Fault> {
        let id = ConversationId::group(me, &ask.id);
        let members = each_once(ask.members);
        let fact = Fact::Group {
            name: ask.name,
            description: ask.description,
            members: members.clone(),
        };
        let entry = self.entry(ask.id, me, fact);
        self.follow().await?;
        let begun = self.folded().begun(&id)?;
        if !begun {
            Conversation::begin(1, &entry)?;
            self.together(me, &members).await?;
            self.append(&id, &entry).await?;
        }
        self.settled(&id, &entry).await?;
        self.view(me, &id).await
    }

    /// Adds dots to a group.
    pub async fn add(&self, me: &Dot, ask: Add) -> Result<ConversationView, Fault> {
        let entry = self.entry(
            ask.id,
            me,
            Fact::Added {
                members: each_once(ask.members),
            },
        );
        self.write(&ask.conversation, &entry).await?;
        self.view(me, &ask.conversation).await
    }

    /// Takes dots out of a group, `me` perhaps.
    pub async fn remove(&self, me: &Dot, ask: Remove) -> Result<Removed, Fault> {
        let members = each_once(ask.members);
        let id = &ask.conversation;
        self.follow().await?;
        let written = {
            let folded = self.folded();
            folded.conversation(me, id)?.written(&ask.id).cloned()
        };
        // Sent again, perhaps by one who left by it and sees nothing here
        // any more. What the host said of the others then is not compared:
        // it may say something else by now.
        let again = match written {
            Some(Written {
                number,
                refused: None,
            }) => {
                let entry = self.at(id, number).await?;
                entry.by == *me
                    && matches!(&entry.fact, Fact::Removed { members: m, .. } if *m == members)
            }
            _ => false,
        };
        if !again {
            let (out, keeps) = {
                let folded = self.folded();
                let conversation = folded.present(me, id)?;
                let there = conversation.members().filter(|dot| members.contains(dot));
                let out: Vec<Dot> = there.cloned().collect();
                (out, conversation.keeper() == Some(me))
            };
            // Those not in it are out of it already: nothing to write.
            if !out.is_empty() {
                let others: Vec<Dot> = out.into_iter().filter(|dot| dot != me).collect();
                let gone = if others.is_empty() || keeps {
                    Vec::new()
                } else {
                    self.directory.gone(&others).await.map_err(storage)?
                };
                let entry = self.entry(ask.id, me, Fact::Removed { members, gone });
                self.folded().conversation(me, id)?.check(&entry)?;
                self.append(id, &entry).await?;
                self.settled(id, &entry).await?;
            }
        }
        let shown = {
            let folded = self.folded();
            match folded.present(me, id) {
                Ok(_) => Some(folded.shown(me, id)?),
                Err(_) => None,
            }
        };
        let conversation = match shown {
            Some(shown) => Some(self.with_words(shown).await?),
            None => None,
        };
        Ok(Removed { conversation })
    }

    /// Everyone who is in a group, for the host to see who should not be.
    pub async fn in_groups(&self) -> Result<Vec<Dot>, Fault> {
        self.follow().await?;
        let folded = self.folded();
        let in_one = |dot: &&Dot| folded.groups(dot).next().is_some();
        Ok(folded.of.keys().filter(in_one).cloned().collect())
    }

    /// Takes `dots` out of every group they are in. The host's to do, once it
    /// no longer lets them in, and nothing any of them asks for.
    ///
    /// Each is written as having left, so a group they kept has another
    /// keeper. What they said stays, and so do their direct conversations:
    /// those are the others' as well. Let in again, they are in a group once
    /// someone adds them, and see it from there on.
    pub async fn leave(&self, dots: &[Dot]) -> Result<(), Fault> {
        self.follow().await?;
        for dot in dots {
            let groups: Vec<ConversationId> = self.folded().groups(dot).cloned().collect();
            for id in groups {
                let left = Fact::Removed {
                    members: vec![dot.clone()],
                    gone: Vec::new(),
                };
                let entry = self.entry(MessageId::random(), dot, left);
                self.append(&id, &entry).await?;
                // It counts for nothing if another took them out first, and
                // they are out all the same.
                if self.folded().present(dot, &id).is_ok() {
                    return Err(Fault::new(
                        Code::Storage,
                        format!("{dot} was taken out of {id} and is in it"),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Says something.
    pub async fn say(&self, me: &Dot, ask: Say) -> Result<MessageView, Fault> {
        let message = ask.id.clone();
        let entry = self.entry(
            ask.id,
            me,
            Fact::Said {
                blocks: ask.blocks,
                reply_to: ask.reply_to,
            },
        );
        self.tell(me, &ask.conversation, &message, &entry).await
    }

    /// Edits a message.
    pub async fn edit(&self, me: &Dot, ask: Edit) -> Result<MessageView, Fault> {
        let message = ask.message.clone();
        let entry = self.entry(
            ask.id,
            me,
            Fact::Edited {
                message: ask.message,
                blocks: ask.blocks,
            },
        );
        self.tell(me, &ask.conversation, &message, &entry).await
    }

    /// Takes a message back.
    pub async fn recall(&self, me: &Dot, ask: Recall) -> Result<MessageView, Fault> {
        let message = ask.message.clone();
        let entry = self.entry(
            ask.id,
            me,
            Fact::Recalled {
                message: ask.message,
            },
        );
        self.tell(me, &ask.conversation, &message, &entry).await
    }

    /// Reacts to a message, or no longer does.
    pub async fn react(&self, me: &Dot, ask: React) -> Result<MessageView, Fault> {
        let message = ask.message.clone();
        let entry = self.entry(
            ask.id,
            me,
            Fact::Reacted {
                message: ask.message,
                emoji: ask.emoji,
                on: ask.on,
            },
        );
        self.tell(me, &ask.conversation, &message, &entry).await
    }

    /// Whether `me` may send a file to a conversation. Asked before the
    /// first byte, and answered as saying something there would be.
    pub async fn may_upload(&self, me: &Dot, ask: &Upload) -> Result<(), Fault> {
        if ask.size > MAX_FILE {
            return Err(Fault::new(
                Code::TooLarge,
                format!("{} bytes, over {MAX_FILE}", ask.size),
            ));
        }
        self.follow().await?;
        let there = {
            let folded = self.folded();
            let conversation = folded.present(me, &ask.conversation)?;
            let direct = conversation.group().is_none();
            direct.then(|| conversation.members().cloned().collect::<Vec<Dot>>())
        };
        if let Some(there) = there {
            self.together(me, &there).await?;
        }
        Ok(())
    }

    /// Whether `me` may fetch a file: they see the message, and it has the
    /// file now.
    pub async fn may_download(&self, me: &Dot, ask: &Download) -> Result<(), Fault> {
        self.follow().await?;
        let folded = self.folded();
        let message = folded
            .conversation(me, &ask.conversation)?
            .message(me, &ask.message)?;
        if message.files.iter().any(|one| one.file == ask.file) {
            return Ok(());
        }
        Err(Fault::new(
            Code::NotFound,
            format!("{} has no such file", ask.message),
        ))
    }

    /// Removes the files no message has: one that was sent for a message
    /// that never came, or whose message was recalled or edited to be
    /// without it. Of a conversation that does not read, or that the logs do
    /// not have, nothing is known and nothing removed.
    pub async fn sweep(&self) -> Result<(), Fault> {
        let mut old: BTreeMap<ConversationId, Vec<FileId>> = BTreeMap::new();
        for (id, file) in self.files.old().await.map_err(storage)? {
            old.entry(id).or_default().push(file);
        }
        for (id, files) in old {
            // Held while they go, so that nothing is said with one of them
            // in between; and let go after each conversation.
            let _alone = self.saying.write().await;
            self.follow().await?;
            let unwanted: Vec<FileId> = {
                let folded = self.folded();
                let known = folded.conversations.get(&id);
                let Some(conversation) = known.filter(|_| !folded.broken.contains_key(&id)) else {
                    continue;
                };
                let wanted: BTreeSet<&FileId> = conversation.files().map(|one| &one.file).collect();
                let old = files.into_iter();
                old.filter(|file| !wanted.contains(file)).collect()
            };
            for file in &unwanted {
                self.files.remove(&id, file).await.map_err(storage)?;
            }
        }
        Ok(())
    }

    /// Notes how far `me` has read, for all their devices.
    pub async fn read(&self, me: &Dot, ask: Read) -> Result<ConversationView, Fault> {
        self.follow().await?;
        let (number, before) = {
            let folded = self.folded();
            let conversation = folded.conversation(me, &ask.conversation)?;
            let message = conversation.message(me, &ask.message)?;
            (message.number, folded.read(me, &ask.conversation))
        };
        if number > before {
            let id = format!("{}_{number}", ask.conversation);
            let mark = Mark {
                conversation: ask.conversation.clone(),
                number,
            };
            let body = serde_json::to_string(&mark).expect("a mark serializes");
            self.store
                .append(&format!("{DOT}{me}"), &id, &body)
                .await
                .map_err(storage)?;
            self.follow().await?;
        }
        self.view(me, &ask.conversation).await
    }

    /// One conversation of `me`'s.
    pub async fn get(&self, me: &Dot, ask: Get) -> Result<ConversationView, Fault> {
        self.follow().await?;
        self.view(me, &ask.conversation).await
    }

    /// `me`'s conversations, the last active first.
    pub async fn list(&self, me: &Dot, ask: List) -> Result<Conversations, Fault> {
        let after = ask.after.map(|c| Active::parse(&c)).transpose()?;
        let limit = limit(ask.limit);
        self.follow().await?;
        // One more than are asked for, to know whether there is a next page.
        let found: Vec<(Active, Shown)> = {
            let folded = self.folded();
            let mut active: Vec<Active> = Vec::new();
            for id in folded.of(me) {
                let conversation = folded.conversation(me, id)?;
                let at = match conversation.last(me)? {
                    Some(message) => message.at,
                    None => conversation.made_at(),
                };
                active.push(Active(at, id.clone()));
            }
            active.sort_by(|a, b| b.cmp(a));
            active.retain(|one| after.as_ref().is_none_or(|after| one < after));
            active.truncate(limit + 1);
            let shown = |one: Active| folded.shown(me, &one.1).map(|shown| (one, shown));
            active.into_iter().map(shown).collect::<Result<_, _>>()?
        };
        let mut conversations = Vec::new();
        let mut last: Option<Cursor> = None;
        let mut next = None;
        let mut room = MAX_ANSWER;
        for (n, (one, shown)) in found.into_iter().enumerate() {
            if n == limit {
                next = last;
                break;
            }
            let view = self.with_words(shown).await?;
            if !fits(&mut room, &view, n == 0) {
                next = last;
                break;
            }
            last = Some(one.cursor());
            conversations.push(view);
        }
        Ok(Conversations {
            conversations,
            next,
        })
    }

    /// Some of a conversation's messages.
    pub async fn messages(&self, me: &Dot, ask: Messages) -> Result<MessagePage, Fault> {
        let page = match (&ask.before, &ask.after) {
            (None, None) => Page::Newest,
            (Some(before), None) => Page::Before(place(before)?),
            (None, Some(after)) => Page::After(place(after)?),
            (Some(_), Some(_)) => {
                return Err(Fault::new(
                    Code::BadRequest,
                    "before a cursor or after one, not both",
                ));
            }
        };
        let id = &ask.conversation;
        self.follow().await?;
        // Filled from the end the asker is at, so that what is left out for
        // its size is what the next page begins with.
        let onward = matches!(page, Page::After(_));
        let nearest: Vec<Wordless> = {
            let folded = self.folded();
            let conversation = folded.conversation(me, id)?;
            let found = conversation.list(me, ask.thread.as_ref(), page, limit(ask.limit))?;
            let shown = found.into_iter().map(|m| wordless(me, conversation, id, m));
            if onward {
                shown.collect()
            } else {
                shown.rev().collect()
            }
        };
        let at = |message: &Wordless| Cursor(message.number.to_string());
        let near = nearest.first().map(at);
        let mut far = None;
        let mut messages = Vec::with_capacity(nearest.len());
        let mut room = MAX_ANSWER;
        'full: for some in nearest.chunks(WORDS) {
            for (one, view) in some.iter().zip(self.words(id, some).await?) {
                if !fits(&mut room, &view, messages.is_empty()) {
                    break 'full;
                }
                far = Some(at(one));
                messages.push(view);
            }
        }
        let (before, after) = if onward { (near, far) } else { (far, near) };
        let after = after.or(ask.after);
        if !onward {
            messages.reverse();
        }
        Ok(MessagePage {
            messages,
            before,
            after,
        })
    }

    /// What is new in a conversation since a place in it.
    pub async fn changes(&self, me: &Dot, ask: Changes) -> Result<Changed, Fault> {
        let mut at = place(&ask.after)?;
        let limit = limit(ask.limit);
        let id = &ask.conversation;
        self.follow().await?;
        let newest = self.folded().present(me, id)?.newest();
        if at > newest {
            return Err(expired());
        }
        let log = talk(id);
        let mut messages = Vec::new();
        let mut told = BTreeSet::new();
        let mut room = MAX_ANSWER;
        'full: while at < newest {
            let rows = self.store.read(&log, at, WORDS).await.map_err(storage)?;
            if rows.is_empty() {
                return Err(broken(&log, at + 1, "it is gone"));
            }
            // Written since the log was folded: for the next time.
            let rows = rows.iter().filter(|row| row.number <= newest);
            let entries = rows.map(|row| Ok((row.number, entry_of(&log, row)?)));
            let entries: Vec<(u64, Entry)> = entries.collect::<Result<_, Fault>>()?;
            let through = entries.last().map(|(number, _)| *number);
            let mut touched: Vec<(u64, Wordless)> = Vec::new();
            {
                let folded = self.folded();
                let conversation = folded.conversation(me, id)?;
                for (number, entry) in entries {
                    let counted = conversation
                        .written(&entry.id)
                        .is_some_and(|w| w.number == number && w.refused.is_none());
                    let message = match entry.fact {
                        Fact::Said { .. } => entry.id,
                        Fact::Edited { message, .. }
                        | Fact::Recalled { message }
                        | Fact::Reacted { message, .. } => message,
                        Fact::Direct { .. }
                        | Fact::Group { .. }
                        | Fact::Added { .. }
                        | Fact::Removed { .. } => continue,
                    };
                    // Not one from before the asker joined.
                    if counted
                        && !told.contains(&message)
                        && let Ok(message) = conversation.message(me, &message)
                    {
                        told.insert(message.id.clone());
                        touched.push((number, wordless(me, conversation, id, message)));
                    }
                }
            }
            let (numbers, shown): (Vec<u64>, Vec<Wordless>) = touched.into_iter().unzip();
            for (number, view) in numbers.into_iter().zip(self.words(id, &shown).await?) {
                if messages.len() == limit || !fits(&mut room, &view, messages.is_empty()) {
                    // From this one on the next time, and of what is before
                    // it there is nothing more to tell.
                    at = number - 1;
                    break 'full;
                }
                messages.push(view);
            }
            at = through.unwrap_or(newest);
        }
        Ok(Changed {
            messages,
            after: Cursor(at.to_string()),
            more: at < newest,
        })
    }

    /// Those of `me`'s conversations that changed after a cursor of this
    /// method's; without one, none, and the cursor of now.
    pub async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<Updates, Fault> {
        let after = after.map(Seen::parse).transpose()?;
        // Everyone who follows asks at every change, and what is folded
        // already is news enough: whoever has been told of that asks again.
        let news = after.as_ref().is_some_and(|a| a.0 < self.folded().change);
        if !news {
            self.follow().await?;
        }
        // One more than are told of at once, to know whether there is more.
        let (now, mut told, found) = {
            let folded = self.folded();
            let now = Seen(folded.change, None);
            let Some(after) = after else {
                return Ok(Updates {
                    events: Vec::new(),
                    after: now.cursor(),
                    more: false,
                });
            };
            if after.0 > folded.change {
                return Err(expired());
            }
            let of = folded.of(me);
            let left = folded.left.get(me).into_iter().flatten();
            let mut changed: Vec<(u64, &ConversationId, bool)> = of
                .map(|id| (folded.changed(me, id), id, true))
                .chain(left.map(|(id, change)| (*change, id, false)))
                // A log that is long is folded in steps: what is not folded
                // to its end yet is told of when it is.
                .filter(|(change, id, _)| *change <= folded.change && !after.has(*change, id))
                .collect();
            changed.sort_unstable();
            changed.truncate(MAX_PAGE + 1);
            let mut found = Vec::with_capacity(changed.len());
            for (change, id, there) in changed {
                let shown = there.then(|| folded.shown(me, id)).transpose()?;
                found.push((Seen(change, Some(id.clone())), id.clone(), shown));
            }
            (now, after, found)
        };
        let mut events = Vec::new();
        let mut room = MAX_ANSWER;
        for (next, id, shown) in found {
            let more = Updates {
                events: Vec::new(),
                after: told.cursor(),
                more: true,
            };
            if events.len() == MAX_PAGE {
                return Ok(Updates { events, ..more });
            }
            let cursor = next.cursor();
            let event = match shown {
                Some(shown) => Event::Conversation {
                    conversation: Box::new(self.with_words(shown).await?),
                    cursor,
                },
                None => Event::Left {
                    conversation: id,
                    cursor,
                },
            };
            if !fits(&mut room, &event, events.is_empty()) {
                return Ok(Updates { events, ..more });
            }
            events.push(event);
            told = next;
        }
        Ok(Updates {
            events,
            after: now.cursor(),
            more: false,
        })
    }

    /// Answers once anything at all, `me`'s or not, may have changed after a
    /// cursor of [`Chat::updates`], as [`Store::changed`] does.
    pub async fn changed(&self, after: &Cursor) -> Result<(), Fault> {
        let Seen(change, _) = Seen::parse(after)?;
        self.store.changed(change).await.map_err(storage)
    }

    /// Writes `entry` and answers with `message` as it reads then.
    async fn tell(
        &self,
        me: &Dot,
        id: &ConversationId,
        message: &MessageId,
        entry: &Entry,
    ) -> Result<MessageView, Fault> {
        self.write(id, entry).await?;
        let shown = {
            let folded = self.folded();
            let conversation = folded.conversation(me, id)?;
            wordless(me, conversation, id, conversation.message(me, message)?)
        };
        let mut views = self.words(id, &[shown]).await?;
        Ok(views.remove(0))
    }

    /// Writes `entry` into a conversation there is, once however often it is
    /// sent, if it is allowed.
    async fn write(&self, id: &ConversationId, entry: &Entry) -> Result<(), Fault> {
        self.follow().await?;
        let next = self.folded().next(id, entry)?;
        match next {
            Next::Nothing => return Ok(()),
            Next::Settle => return self.settled(id, entry).await,
            Next::Ask { there, new } => self.apart(&there, &new).await?,
            Next::Write => {}
        }
        match &entry.fact {
            Fact::Said { blocks, .. } | Fact::Edited { blocks, .. }
                if !blocks::files(blocks).is_empty() =>
            {
                let _with_files = self.saying.read().await;
                self.have(id, blocks).await?;
                self.append(id, entry).await?;
            }
            _ => self.append(id, entry).await?,
        }
        self.settled(id, entry).await
    }

    /// Refuses blocks with a file whose bytes are not here, or are not as
    /// many as they say.
    async fn have(&self, id: &ConversationId, blocks: &[Block]) -> Result<(), Fault> {
        for Bytes { file, size } in blocks::files(blocks) {
            match self.files.size(id, &file).await.map_err(storage)? {
                Some(there) if there == size => {}
                Some(there) => {
                    return Err(Fault::new(
                        Code::BadContent,
                        format!("{file} has {there} bytes, not {size}"),
                    ));
                }
                None => {
                    return Err(Fault::new(
                        Code::NoFile,
                        format!("{file} is not here; send it first"),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Appends `entry` and folds what is in the log then.
    async fn append(&self, id: &ConversationId, entry: &Entry) -> Result<(), Fault> {
        let body = serde_json::to_string(entry).expect("an entry serializes");
        self.store
            .append(&talk(id), entry.id.as_str(), &body)
            .await
            .map_err(storage)?;
        self.follow().await
    }

    /// Whether the log holds `entry` and it counted. Not if its id is
    /// another entry's, nor if something written first made it no longer
    /// allowed.
    async fn settled(&self, id: &ConversationId, entry: &Entry) -> Result<(), Fault> {
        let written = {
            let folded = self.folded();
            let conversation = folded.conversation(&entry.by, id)?;
            conversation.written(&entry.id).cloned()
        };
        let Some(Written { number, refused }) = written else {
            return Err(Fault::new(
                Code::Storage,
                format!("{} was written and is not in the log", entry.id),
            ));
        };
        if !self.at(id, number).await?.same(entry) {
            return Err(Fault::new(
                Code::Conflict,
                format!("{} was used for something else", entry.id),
            ));
        }
        match refused {
            Some(fault) => Err(fault),
            None => Ok(()),
        }
    }

    fn folded(&self) -> RwLockReadGuard<'_, Folded> {
        self.folded.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn folding(&self) -> RwLockWriteGuard<'_, Folded> {
        self.folded.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folds every log as far as the store had it when this was called, or
    /// further. Many who ask at once are answered by one look at the store:
    /// whoever waited while one began and ended has what they came for.
    async fn follow(&self) -> Result<(), Fault> {
        let before = self.begun.load(Ordering::SeqCst);
        let mut ended = self.ended.lock().await;
        if *ended > before {
            return Ok(());
        }
        let this = self.begun.fetch_add(1, Ordering::SeqCst) + 1;
        self.fold().await?;
        *ended = this;
        Ok(())
    }

    /// Only one of these runs at a time: see [`Chat::follow`].
    async fn fold(&self) -> Result<(), Fault> {
        loop {
            let after = self.folded().change;
            let changes = self.store.changes(after, ROWS).await.map_err(storage)?;
            let all = changes.len() < ROWS;
            for change in changes {
                if let Some(id) = change.log.strip_prefix(TALK) {
                    // Another name is no conversation's: not chat's log.
                    if let Ok(id) = id.parse::<ConversationId>() {
                        self.fold_talk(&change, &id).await?;
                    }
                } else if let Some(dot) = change.log.strip_prefix(DOT)
                    && let Ok(dot) = dot.parse()
                {
                    self.fold_marks(&change, &dot).await?;
                }
                self.folding().change = change.change;
            }
            if all {
                return Ok(());
            }
        }
    }

    async fn fold_talk(&self, change: &Change, id: &ConversationId) -> Result<(), Fault> {
        loop {
            let newest = {
                let folded = self.folded();
                if folded.broken.contains_key(id) {
                    return Ok(());
                }
                let conversation = folded.conversations.get(id);
                conversation.map_or(0, Conversation::newest)
            };
            let rows = self.store.read(&change.log, newest, ROWS).await;
            let rows = rows.map_err(storage)?;
            let mut folded = self.folding();
            folded.fold_talk(change, id, &rows);
            if rows.len() < ROWS {
                return Ok(());
            }
        }
    }

    async fn fold_marks(&self, change: &Change, dot: &Dot) -> Result<(), Fault> {
        loop {
            let newest = self.folded().marks.get(dot).map_or(0, |marks| marks.newest);
            let rows = self.store.read(&change.log, newest, ROWS).await;
            let rows = rows.map_err(storage)?;
            self.folding().fold_marks(change, dot, &rows);
            if rows.len() < ROWS {
                return Ok(());
            }
        }
    }

    /// Refuses `others` that may not be in one conversation with `me` and
    /// each other. `me` among them is no other.
    async fn together(
        &self,
        me: &Dot,
        others: impl IntoIterator<Item = &Dot>,
    ) -> Result<(), Fault> {
        let others: Vec<Dot> = others.into_iter().filter(|o| *o != me).cloned().collect();
        self.apart(std::slice::from_ref(me), &others).await
    }

    /// Refuses `new` that may not join `there`.
    async fn apart(&self, there: &[Dot], new: &[Dot]) -> Result<(), Fault> {
        match self.directory.apart(there, new).await.map_err(storage)? {
            None => Ok(()),
            Some((one, other)) => Err(Fault::new(
                Code::Unreachable,
                format!("{one} and {other} cannot be in one conversation"),
            )),
        }
    }

    fn entry(&self, id: MessageId, by: &Dot, fact: Fact) -> Entry {
        Entry {
            id,
            by: by.clone(),
            at: (self.clock)(),
            fact,
        }
    }

    /// The entry a conversation's log holds under `number`.
    async fn at(&self, id: &ConversationId, number: u64) -> Result<Entry, Fault> {
        let log = talk(id);
        let rows = self
            .store
            .read(&log, number - 1, 1)
            .await
            .map_err(storage)?;
        match rows.first() {
            Some(row) if row.number == number => entry_of(&log, row),
            _ => Err(broken(&log, number, "it is gone")),
        }
    }

    async fn view(&self, me: &Dot, id: &ConversationId) -> Result<ConversationView, Fault> {
        let shown = self.folded().shown(me, id)?;
        self.with_words(shown).await
    }

    /// The conversation with what its last message says.
    async fn with_words(&self, shown: Shown) -> Result<ConversationView, Fault> {
        let Shown { mut view, last } = shown;
        if let Some(last) = last {
            view.last = self.words(&view.id, &[last]).await?.pop();
        }
        Ok(view)
    }

    /// The messages with what they say, as many as are given and in their
    /// order. All are of one conversation.
    async fn words(
        &self,
        id: &ConversationId,
        messages: &[Wordless],
    ) -> Result<Vec<MessageView>, Fault> {
        let log = talk(id);
        let numbers: BTreeSet<u64> = messages.iter().filter_map(|m| m.words).collect();
        let mut entries: BTreeMap<u64, Entry> = BTreeMap::new();
        let mut wanted = numbers.iter().copied().peekable();
        while let Some(first) = wanted.next() {
            // Those that are near are read at once, with what is between.
            let mut last = first;
            while let Some(next) = wanted.next_if(|n| *n < first + WORDS as u64) {
                last = next;
            }
            let count = (last - first + 1) as usize;
            let rows = self.store.read(&log, first - 1, count).await;
            for row in rows.map_err(storage)? {
                if numbers.contains(&row.number) {
                    entries.insert(row.number, entry_of(&log, &row)?);
                }
            }
        }
        let with_words = |message: &Wordless| {
            let mut view = message.view.clone();
            if let Some(number) = message.words {
                view.blocks = match entries.get(&number).map(|entry| &entry.fact) {
                    Some(Fact::Said { blocks, .. } | Fact::Edited { blocks, .. }) => blocks.clone(),
                    Some(_) => return Err(broken(&log, number, "it is no message")),
                    None => return Err(broken(&log, number, "it is gone")),
                };
            }
            Ok(view)
        };
        messages.iter().map(with_words).collect()
    }
}

/// What is to be done to write an entry.
enum Next {
    /// An entry of its id is there: it may be this one, sent again.
    Settle,
    /// It is so already.
    Nothing,
    /// The directory says whether `new` may be with those `there`; then it
    /// is written.
    Ask {
        there: Vec<Dot>,
        new: Vec<Dot>,
    },
    Write,
}

/// A message as it is shown, but for what it says.
struct Wordless {
    view: MessageView,
    /// Its number in the log, and the one its words are under; none if it
    /// was recalled.
    number: u64,
    words: Option<u64>,
}

/// A conversation as it is shown, but for what its last message says.
struct Shown {
    view: ConversationView,
    last: Option<Wordless>,
}

fn wordless(
    me: &Dot,
    conversation: &Conversation,
    id: &ConversationId,
    message: &Message,
) -> Wordless {
    let reactions = message.reactions.iter().map(|r| ReactionView {
        emoji: r.emoji.clone(),
        count: r.by.len() as u64,
        mine: r.by.contains(me),
        by: r.by.iter().take(MAX_NAMED).cloned().collect(),
    });
    Wordless {
        view: MessageView {
            id: message.id.clone(),
            conversation: id.clone(),
            by: message.by.clone(),
            at: message.at,
            blocks: Vec::new(),
            mentions: message.mentions.clone(),
            reply_to: conversation.answers(me, message).cloned(),
            thread: conversation.thread(me, message).cloned(),
            edits: message.edits,
            edited_at: message.edited_at,
            recalled: message.recalled(),
            reactions: reactions.collect(),
        },
        number: message.number,
        words: message.words,
    }
}

impl Folded {
    /// The conversation, whether or not `me` is in it: the caller asks. Of
    /// one that is set aside only those in it are told.
    fn conversation(&self, me: &Dot, id: &ConversationId) -> Result<&Conversation, Fault> {
        let conversation = self.conversations.get(id).ok_or_else(unknown)?;
        match self.broken.get(id) {
            None => Ok(conversation),
            Some(fault) if conversation.sees(me, conversation.newest()) => Err(fault.clone()),
            Some(_) => Err(unknown()),
        }
    }

    /// What is to be done to write `entry`, if it is allowed.
    fn next(&self, id: &ConversationId, entry: &Entry) -> Result<Next, Fault> {
        // Someone outside learns nothing, not even that an id is taken.
        let conversation = self.present(&entry.by, id)?;
        if conversation.written(&entry.id).is_some() {
            return Ok(Next::Settle);
        }
        conversation.check(entry)?;
        let mut there: Vec<Dot> = conversation.members().cloned().collect();
        Ok(match &entry.fact {
            Fact::Added { members } => {
                let new = members.iter().filter(|dot| !there.contains(dot));
                let new: Vec<Dot> = new.cloned().collect();
                if new.is_empty() {
                    return Ok(Next::Nothing);
                }
                Next::Ask { there, new }
            }
            Fact::Reacted { message, emoji, on }
                if conversation
                    .message(&entry.by, message)?
                    .reacts(&entry.by, emoji)
                    == *on =>
            {
                Next::Nothing
            }
            // An edit and a reaction say something too. A recall does not,
            // nor does taking a reaction back: they are always the writer's
            // to make.
            Fact::Said { .. } | Fact::Edited { .. } | Fact::Reacted { on: true, .. } => {
                there.retain(|dot| *dot != entry.by);
                let by = vec![entry.by.clone()];
                match conversation.group() {
                    // Whoever else is kept apart in a group, or is gone from
                    // it, keeps this one from nothing.
                    Some(_) => Next::Ask { there, new: by },
                    None => Next::Ask {
                        there: by,
                        new: there,
                    },
                }
            }
            _ => Next::Write,
        })
    }

    /// The conversation, if `me` is in it now.
    fn present(&self, me: &Dot, id: &ConversationId) -> Result<&Conversation, Fault> {
        let conversation = self.conversation(me, id)?;
        if !conversation.sees(me, conversation.newest()) {
            return Err(unknown());
        }
        Ok(conversation)
    }

    fn shown(&self, me: &Dot, id: &ConversationId) -> Result<Shown, Fault> {
        let conversation = self.conversation(me, id)?;
        let (kind, name, description) = match conversation.group() {
            Some(group) => (Kind::Group, group.name.clone(), group.description.clone()),
            None => (Kind::Direct, String::new(), String::new()),
        };
        let last = conversation.last(me)?;
        Ok(Shown {
            view: ConversationView {
                id: id.clone(),
                kind,
                name,
                description,
                members: conversation.members().cloned().collect(),
                made_by: conversation.made_by().clone(),
                keeper: conversation.keeper().cloned(),
                made_at: conversation.made_at(),
                last: None,
                unread: conversation.unread(me, self.read(me, id))? as u64,
                place: Cursor(conversation.newest().to_string()),
            },
            last: last.map(|message| wordless(me, conversation, id, message)),
        })
    }

    /// Folds what a conversation's log has after what was folded of it.
    fn fold_talk(&mut self, Change { change, log }: &Change, id: &ConversationId, rows: &[Row]) {
        self.changed.insert(id.clone(), *change);
        for row in rows {
            let entry = match entry_of(log, row) {
                Ok(entry) => entry,
                Err(fault) => {
                    self.broken.insert(id.clone(), fault);
                    return;
                }
            };
            let (joined, left) = match self.conversations.get_mut(id) {
                None => {
                    let begun = match Conversation::begin(row.number, &entry) {
                        Ok(begun) => begun,
                        Err(fault) => {
                            let fault = broken(log, row.number, fault);
                            self.broken.insert(id.clone(), fault);
                            return;
                        }
                    };
                    let members = begun.members().cloned().collect();
                    self.conversations.insert(id.clone(), begun);
                    (members, Vec::new())
                }
                // Left out if it is refused, and noted as that.
                Some(conversation) => match (conversation.apply(row.number, &entry), entry.fact) {
                    (Ok(()), Fact::Added { members }) => (members, Vec::new()),
                    (Ok(()), Fact::Removed { members, .. }) => (Vec::new(), members),
                    _ => (Vec::new(), Vec::new()),
                },
            };
            for dot in joined {
                if let Some(left) = self.left.get_mut(&dot) {
                    left.remove(id);
                }
                self.of.entry(dot).or_default().insert(id.clone());
            }
            for dot in left {
                // Not one who was not in it to begin with.
                if self.of.get_mut(&dot).is_some_and(|of| of.remove(id)) {
                    let left = self.left.entry(dot).or_default();
                    left.insert(id.clone(), *change);
                }
            }
        }
    }

    /// Folds what a dot's own log has after what was folded of it.
    fn fold_marks(&mut self, Change { change, .. }: &Change, dot: &Dot, rows: &[Row]) {
        let marks = self.marks.entry(dot.clone()).or_default();
        for row in rows {
            marks.newest = row.number;
            // One that does not read is passed over: each says how far for
            // itself, and the next one makes up for it.
            let Ok(mark) = serde_json::from_str::<Mark>(&row.body) else {
                continue;
            };
            let read = marks.read.entry(mark.conversation).or_default();
            // Two devices may write out of order: the furthest counts.
            if mark.number > read.number {
                *read = ReadTo {
                    number: mark.number,
                    change: *change,
                };
            }
        }
    }

    /// Those `me` is in, but for the ones set aside.
    fn of(&self, me: &Dot) -> impl Iterator<Item = &ConversationId> {
        let of = self.of.get(me).into_iter().flatten();
        of.filter(|id| !self.broken.contains_key(id))
    }

    /// The groups among them.
    fn groups(&self, me: &Dot) -> impl Iterator<Item = &ConversationId> {
        self.of(me).filter(|id| {
            let conversation = self.conversations.get(*id);
            conversation.is_some_and(|c| c.group().is_some())
        })
    }

    /// Whether the conversation has begun. One whose first entry does not
    /// read has, and nobody can be told more of it.
    fn begun(&self, id: &ConversationId) -> Result<bool, Fault> {
        match (self.conversations.contains_key(id), self.broken.get(id)) {
            (false, Some(fault)) => Err(fault.clone()),
            (begun, _) => Ok(begun),
        }
    }

    /// The number up to which `dot` has read the conversation.
    fn read(&self, dot: &Dot, id: &ConversationId) -> u64 {
        self.marks
            .get(dot)
            .and_then(|marks| marks.read.get(id))
            .map_or(0, |read| read.number)
    }

    /// The latest change to what `dot` sees of the conversation: an entry in
    /// it, or how far they have read.
    fn changed(&self, dot: &Dot, id: &ConversationId) -> u64 {
        let read = self.marks.get(dot).and_then(|marks| marks.read.get(id));
        let written = self.changed.get(id).copied().unwrap_or(0);
        written.max(read.map_or(0, |read| read.change))
    }
}

/// How far a follower has been told: of every change before this one, and of
/// this one's conversations up to the one named, or all of them. Several
/// conversations may be told of under one change (see [`ReadTo::change`]).
struct Seen(u64, Option<ConversationId>);

impl Seen {
    fn has(&self, change: u64, id: &ConversationId) -> bool {
        change < self.0 || change == self.0 && self.1.as_ref().is_none_or(|last| id <= last)
    }

    fn cursor(&self) -> Cursor {
        Cursor(match &self.1 {
            None => self.0.to_string(),
            Some(id) => format!("{}.{id}", self.0),
        })
    }

    fn parse(cursor: &Cursor) -> Result<Seen, Fault> {
        let (change, id) = match cursor.0.split_once('.') {
            None => (cursor.0.as_str(), None),
            Some((change, id)) => (change, Some(id.parse().map_err(|_| not_ours(cursor))?)),
        };
        Ok(Seen(change.parse().map_err(|_| not_ours(cursor))?, id))
    }
}

/// When a conversation was last active, for the order they are listed in.
/// The id settles two of the same moment.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Active(u64, ConversationId);

impl Active {
    fn cursor(&self) -> Cursor {
        Cursor(format!("{}.{}", self.0, self.1))
    }

    fn parse(cursor: &Cursor) -> Result<Active, Fault> {
        cursor
            .0
            .split_once('.')
            .and_then(|(at, id)| Some(Active(at.parse().ok()?, id.parse().ok()?)))
            .ok_or_else(|| not_ours(cursor))
    }
}

fn place(cursor: &Cursor) -> Result<u64, Fault> {
    cursor.0.parse().map_err(|_| not_ours(cursor))
}

fn not_ours(cursor: &Cursor) -> Fault {
    Fault::new(
        Code::BadRequest,
        format!("{:?} is not a cursor from here", cursor.0),
    )
}

fn expired() -> Fault {
    Fault::new(
        Code::ResumeExpired,
        "the cursor is later than all there is; read everything again",
    )
}

fn limit(asked: Option<u32>) -> usize {
    asked.map_or(PAGE, |n| (n as usize).clamp(1, MAX_PAGE))
}

/// Whether `view` still goes into an answer with `room` left, which it then
/// takes. The first always does, or a page could be empty and never end.
fn fits(room: &mut usize, view: &impl Serialize, first: bool) -> bool {
    let bytes = serde_json::to_vec(view).expect("a view serializes").len();
    let fits = first || bytes <= *room;
    *room = room.saturating_sub(bytes);
    fits
}

/// The dots in one order, each once: how often one is named, and where,
/// makes no difference to what is asked, a retry included.
fn each_once(dots: Vec<Dot>) -> Vec<Dot> {
    BTreeSet::from_iter(dots).into_iter().collect()
}

/// What someone outside a conversation is told, there or not.
fn unknown() -> Fault {
    Fault::new(Code::NotFound, "no such conversation")
}

fn entry_of(log: &str, row: &Row) -> Result<Entry, Fault> {
    serde_json::from_str(&row.body).map_err(|e| broken(log, row.number, e))
}

fn storage(e: StoreError) -> Fault {
    Fault::new(Code::Storage, e.to_string())
}

/// The log holds something chat did not write there. It is not served
/// around: what it says cannot be known.
fn broken(log: &str, number: u64, why: impl std::fmt::Display) -> Fault {
    Fault::new(Code::Storage, format!("{log}, entry {number}: {why}"))
}
