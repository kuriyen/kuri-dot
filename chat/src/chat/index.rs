//! What a host needs that keeps an index of what is said, so that a dot can
//! find it again.
//!
//! The index is the host's, and may be behind: [`Chat::touched`] is what it is
//! made of, and what someone looks for in it is then asked of the chat,
//! as they see it now ([`Chat::sight`], [`Chat::found`]).

use super::*;

/// A message as it is now, whoever sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub id: MessageId,
    /// Its number in the log, by which [`Chat::sight`] says who sees it.
    pub number: u64,
    pub by: Dot,
    pub at: u64,
    /// None of it once it is taken back.
    pub blocks: Vec<Block>,
}

/// Some of what happened in a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// Each message once that was said, edited or taken back.
    pub messages: Vec<Said>,
    /// The number to go on after.
    pub after: u64,
    /// Whether there was more by then.
    pub more: bool,
}

/// The conversation that the log of this name is of; none if it is another
/// log of chat's.
pub fn conversation_of(log: &str) -> Option<ConversationId> {
    match whose(log) {
        Some(Of::Talk(id)) => Some(id),
        _ => None,
    }
}

impl Chat {
    /// The messages that were said, edited or taken back in a conversation
    /// after its entry `after`, 0 for all of them, each as it is now: of one
    /// that changes again, that is told again.
    ///
    /// This is for the host alone. No dot is asked for, and nothing it
    /// answers with is any dot's to see.
    pub async fn touched(&self, id: &ConversationId, after: u64) -> Result<Touched, Fault> {
        self.follow().await?;
        let log = talk(id);
        let rows = self.logs.store().read(&log, after, MAX_PAGE).await;
        let mut rows = rows.map_err(storage)?;
        let (messages, newest): (Vec<Message>, u64) = {
            let folded = self.folded();
            if let Some(fault) = folded.broken.get(id) {
                return Err(fault.clone());
            }
            let conversation = folded.conversations.get(id).ok_or_else(unknown)?;
            // Written since the log was folded: for the next time.
            rows.retain(|row| row.number <= conversation.newest());
            if rows.is_empty() && after < conversation.newest() {
                return Err(broken(&log, after + 1, "it is gone"));
            }
            let mut messages = BTreeMap::new();
            for row in &rows {
                // One that was left out changed nothing: the message is told
                // as it is all the same.
                let entry = entry_of(&log, row)?;
                let message = match entry.fact {
                    Fact::Said { .. } => entry.id,
                    Fact::Edited { message, .. } | Fact::Recalled { message } => message,
                    _ => continue,
                };
                if let Some(message) = conversation.named(&message) {
                    messages.insert(message.number, message.clone());
                }
            }
            (messages.into_values().collect(), conversation.newest())
        };
        let words = self.says(id, messages.iter().filter_map(|m| m.words));
        let mut words = words.await?;
        let said = |message: Message| Said {
            blocks: (message.words)
                .and_then(|number| words.remove(&number))
                .unwrap_or_default(),
            id: message.id,
            number: message.number,
            by: message.by,
            at: message.at,
        };
        let messages = messages.into_iter().map(said).collect();
        let after = rows.last().map_or(after, |row| row.number);
        Ok(Touched {
            messages,
            after,
            more: after < newest,
        })
    }

    /// The conversations `me` is in, each with the number of the first entry
    /// they see: of the messages there, those numbered so or later. One whose
    /// log does not read is left out, as if they were not in it.
    pub async fn sight(&self, me: &Dot) -> Result<Vec<(ConversationId, u64)>, Fault> {
        self.follow().await?;
        let folded = self.folded();
        let seen = |id: &ConversationId| {
            let conversation = folded.conversation(me, id).ok()?;
            Some((id.clone(), conversation.since(me).ok()?))
        };
        Ok(folded.of(me).filter_map(seen).collect())
    }

    /// Up to `most`, and to [`MAX_PAGE`], of the groups `me` is in, by what `holds` says of what one
    /// is called and is for, the last active first.
    pub async fn groups(
        &self,
        me: &Dot,
        holds: impl Fn(&str, &str) -> bool,
        most: usize,
    ) -> Result<Vec<ConversationView>, Fault> {
        self.follow().await?;
        let shown: Vec<Shown> = {
            let folded = self.folded();
            let mut active = folded.active(me, |conversation| {
                let group = conversation.group();
                group.is_some_and(|group| holds(&group.name, &group.description))
            })?;
            active.truncate(most.min(MAX_PAGE));
            let shown = active.iter().map(|one| folded.shown(me, &one.1));
            shown.collect::<Result<_, _>>()?
        };
        let mut groups = Vec::with_capacity(shown.len());
        for one in shown {
            groups.push(self.with_words(one).await?);
        }
        Ok(groups)
    }

    /// Those of `messages`, each in its conversation, that `me` sees and that
    /// are not taken back, as they see them and in the order given. Of the
    /// others nothing is said, nor of a conversation `me` is not in.
    pub async fn found(
        &self,
        me: &Dot,
        messages: &[(ConversationId, MessageId)],
    ) -> Result<Vec<MessageView>, Fault> {
        self.follow().await?;
        let mut of: BTreeMap<&ConversationId, Vec<(usize, Wordless)>> = BTreeMap::new();
        {
            let folded = self.folded();
            for (n, (id, message)) in messages.iter().enumerate() {
                let conversation = match folded.conversation(me, id) {
                    Ok(conversation) => conversation,
                    Err(fault) if fault.code == Code::NotFound => continue,
                    Err(fault) => return Err(fault),
                };
                if let Ok(message) = conversation.message(me, message)
                    && !message.recalled()
                {
                    let seen = wordless(me, conversation, id, message);
                    of.entry(id).or_default().push((n, seen));
                }
            }
        }
        let mut found = Vec::new();
        for (id, seen) in of {
            let (numbers, seen): (Vec<usize>, Vec<Wordless>) = seen.into_iter().unzip();
            found.extend(numbers.into_iter().zip(self.words(id, &seen).await?));
        }
        found.sort_by_key(|(n, _)| *n);
        Ok(found.into_iter().map(|(_, view)| view).collect())
    }
}
