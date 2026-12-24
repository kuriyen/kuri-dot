//! Notes over a [`Store`]: what is asked, checked against the rules, written
//! to a log, and answered from the logs.
//!
//! **Nobody reads what someone wrote whom their host keeps them from.** A
//! note is shared with nobody who is kept from anyone who has it, or who ever
//! wrote in it. Where two are kept from one another only afterwards, neither
//! sees a note that both have or had a hand in, for as long as both are here;
//! the others who have it go on.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use kuri_dot_log::folded::{self as log, Fold, Logs};
use kuri_dot_log::store::{Change, Row, Store, StoreError};
use kuri_dot_log::{Directory, Dot, Id};
use serde::Serialize;

use crate::api::{self, *};
use crate::entry::{Entry, Fact};
use crate::fault::{Code, Fault};
use crate::id::NoteId;
use crate::note::{self, Note, Written};

/// The most notes one dot makes, but for those deleted since.
pub const MAX_MADE: usize = 2000;

/// The most notes in one answer.
pub const MAX_NOTES: usize = 200;

/// The most bytes of notes in one list's answer, as JSON. What would go over
/// it waits for the next. A transport's frame must hold it.
pub const MAX_ANSWER: usize = 512 * 1024;

/// How many characters of a text, and how many items of a list, are told in
/// short.
pub const MAX_START: usize = 200;
pub const MAX_FIRST: usize = 5;

const NOTE: &str = "note/";

/// Notes, for a host that has proved who is asking: the `me` of every method
/// is never something a request says of itself.
pub struct Notes {
    /// Every log folded, brought up to the store's newest change at each
    /// request. A store may have other writers than this one.
    logs: Logs<Folded>,
    directory: Arc<dyn Directory>,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl std::fmt::Debug for Notes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notes").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Folded {
    notes: HashMap<NoteId, Note>,
    /// Those whose log holds something that does not read, and why. They are
    /// set aside as far as they were folded, and nobody else's is held up.
    broken: HashMap<NoteId, Fault>,
    /// The latest change to each.
    changed: HashMap<NoteId, u64>,
    /// Those a dot has.
    of: HashMap<Dot, BTreeSet<NoteId>>,
    /// The latest change to which notes a dot has.
    listed: HashMap<Dot, u64>,
}

/// What is new for someone who follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updates {
    /// A [`Told::Changed`], if something is.
    pub told: Option<Told>,
    /// Where to go on.
    pub after: Cursor,
}

/// Who asks, and what those of the notes they ask about are to them.
struct Asker<'a> {
    me: &'a Dot,
    /// Whom the host was asked about. What is said of nobody else holds.
    asked: BTreeSet<Dot>,
    /// Those here whom they are kept from.
    kept: HashSet<Dot>,
    gone: HashSet<Dot>,
}

impl Notes {
    /// Notes over `store`, with `clock` for the time in Unix milliseconds.
    pub fn new(
        store: Arc<dyn Store>,
        directory: Arc<dyn Directory>,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Notes {
        Notes {
            logs: Logs::new(store),
            directory,
            clock: Box::new(clock),
        }
    }

    /// `me`'s notes in short.
    pub async fn list(&self, me: &Dot, ask: List) -> Result<api::Notes, Fault> {
        let after = ask.after.as_ref().map(spot).transpose()?;
        self.follow().await?;
        let about = {
            let folded = self.folded();
            folded.about(folded.mine(me))
        };
        let asker = self.asker(me, about).await?;
        let folded = self.folded();
        let mine = folded
            .mine(me)
            .filter_map(|id| folded.note(&asker, id).ok());
        // The last changed first, and those of one moment by their names.
        let mut mine: Vec<((u64, &NoteId), &Note)> = mine
            .map(|(id, note)| ((note.last().1, id), note))
            .filter(|((at, id), _)| after.as_ref().is_none_or(|(a, i)| (*at, *id) < (*a, i)))
            .collect();
        mine.sort_unstable_by(|(a, _), (b, _)| b.cmp(a));
        let mut notes: Vec<Brief> = Vec::new();
        let mut next = None;
        let mut room = MAX_ANSWER;
        for ((_, id), note) in mine {
            let brief = asker.brief(id, note);
            if notes.len() == MAX_NOTES || !fits(&mut room, &brief, notes.is_empty()) {
                next = notes.last().map(spot_of);
                break;
            }
            notes.push(brief);
        }
        Ok(api::Notes { notes, next })
    }

    /// One note.
    pub async fn get(&self, me: &Dot, ask: Get) -> Result<NoteView, Fault> {
        self.follow().await?;
        self.view(me, &ask.note).await
    }

    /// Makes a note.
    pub async fn make(&self, me: &Dot, ask: Make) -> Result<Changed, Fault> {
        let Make { id, title, what } = ask;
        let note = NoteId::made(me, &id);
        let entry = self.entry(id, me, Fact::Made { title, what });
        self.follow().await?;
        let (begun, made) = {
            let folded = self.folded();
            (folded.begun(&note)?, folded.made(me))
        };
        if !begun {
            Note::begin(1, &entry)?;
            if made >= MAX_MADE {
                let detail = format!("{made} notes: at most {MAX_MADE}");
                return Err(Fault::new(Code::TooMuch, detail));
            }
            self.append(&note, &entry).await?;
        }
        self.settled(&note, &entry).await?;
        self.now(me, &note).await
    }

    /// Calls a note something else.
    pub async fn title(&self, me: &Dot, ask: Title) -> Result<Changed, Fault> {
        let fact = Fact::Titled { title: ask.title };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Changes a note's text.
    pub async fn write(&self, me: &Dot, ask: Write) -> Result<Changed, Fault> {
        let Write { seen, text, .. } = ask;
        let fact = Fact::Wrote { seen, text };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Puts items on a list.
    pub async fn add(&self, me: &Dot, ask: Add) -> Result<Changed, Fault> {
        let Add { items, to, .. } = ask;
        let fact = Fact::Added { items, to };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Changes what an item says.
    pub async fn reword(&self, me: &Dot, ask: Reword) -> Result<Changed, Fault> {
        let Reword {
            item, seen, text, ..
        } = ask;
        let fact = Fact::Worded { item, seen, text };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Ticks items, or no longer.
    pub async fn tick(&self, me: &Dot, ask: Tick) -> Result<Changed, Fault> {
        let Tick { items, done, .. } = ask;
        let fact = Fact::Ticked { items, done };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Puts an item elsewhere on its list.
    pub async fn move_item(&self, me: &Dot, ask: Move) -> Result<Changed, Fault> {
        let Move { item, to, .. } = ask;
        let fact = Fact::Moved { item, to };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Takes items off a list.
    pub async fn remove(&self, me: &Dot, ask: Remove) -> Result<Changed, Fault> {
        let fact = Fact::Removed { items: ask.items };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Shares a note with someone.
    pub async fn share(&self, me: &Dot, ask: Share) -> Result<Changed, Fault> {
        let fact = Fact::Shared { with: ask.with };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Takes someone out of a note.
    pub async fn unshare(&self, me: &Dot, ask: Unshare) -> Result<Changed, Fault> {
        let fact = Fact::Unshared { with: ask.with };
        self.write_fact(me, ask.note, ask.id, fact).await
    }

    /// Does away with a note.
    pub async fn delete(&self, me: &Dot, ask: Delete) -> Result<Changed, Fault> {
        self.write_fact(me, ask.note, ask.id, Fact::Deleted {})
            .await
    }

    /// What changed of `me`'s notes after a cursor of this method's; without
    /// one, nothing, and the cursor of now.
    pub async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<Updates, Fault> {
        let after = after.map(place).transpose()?;
        // Everyone who follows asks at every change, and what is folded
        // already is news enough: whoever has been told of that asks again.
        let news = after.is_some_and(|after| after < self.folded().change);
        if !news {
            self.follow().await?;
        }
        let (now, ids, about, list) = {
            let folded = self.folded();
            let now = Cursor(folded.change.to_string());
            let Some(after) = after else {
                return Ok(Updates {
                    told: None,
                    after: now,
                });
            };
            if after > folded.change {
                return Err(Fault::new(
                    Code::ResumeExpired,
                    "the cursor is later than all there is; read everything again",
                ));
            }
            let new = |id: &&NoteId| folded.changed.get(*id).is_some_and(|n| *n > after);
            let ids: Vec<NoteId> = folded.mine(me).filter(new).cloned().collect();
            let about = folded.about(&ids);
            let list = folded.listed.get(me).is_some_and(|n| *n > after);
            (now, ids, about, list)
        };
        let asker = self.asker(me, about).await?;
        let notes: Vec<NoteId> = {
            let folded = self.folded();
            let seen = ids.into_iter();
            seen.filter(|id| folded.note(&asker, id).is_ok()).collect()
        };
        let cursor = now.clone();
        let told = (list || !notes.is_empty()).then_some(Told::Changed {
            notes,
            list,
            cursor,
        });
        Ok(Updates { told, after: now })
    }

    /// Answers once anything at all, `me`'s or not, may have changed after a
    /// cursor of [`Notes::updates`], as [`Store::changed`] does.
    pub async fn changed(&self, after: &Cursor) -> Result<(), Fault> {
        let after = place(after)?;
        self.logs.store().changed(after).await.map_err(storage)
    }

    /// Writes `fact` in a note there is, once however often it is sent, if it
    /// is allowed, and answers with the note as it is then.
    async fn write_fact(
        &self,
        me: &Dot,
        note: NoteId,
        request: Id,
        fact: Fact,
    ) -> Result<Changed, Fault> {
        let entry = self.entry(request, me, fact);
        self.write_entry(&note, &entry).await?;
        self.now(me, &note).await
    }

    async fn write_entry(&self, id: &NoteId, entry: &Entry) -> Result<(), Fault> {
        let me = &entry.by;
        self.follow().await?;
        let written = {
            let folded = self.folded();
            let note = folded.notes.get(id).ok_or_else(unknown)?;
            note.written(&entry.id).cloned()
        };
        // Sent again, perhaps by one who sees nothing here any more.
        if let Some(Written { number, refused }) = &written
            && self.at(id, *number).await?.same(entry)
        {
            return refused.clone().map_or(Ok(()), Err);
        }
        // Someone outside learns nothing, not even that an id is taken.
        let there = self.seen(me, id, |asker, _, note| {
            if written.is_some() {
                return Err(used(&entry.id));
            }
            note.check(entry)?;
            // Of who is gone, only what they wrote is still there.
            let having = note.having().into_iter();
            let here = having.filter(|dot| !asker.gone.contains(dot));
            let there: BTreeSet<Dot> = here.chain(note.hands().iter().cloned()).collect();
            Ok(there.into_iter().collect::<Vec<Dot>>())
        });
        let there = there.await?;
        if let Fact::Shared { with } = &entry.fact {
            self.may_join(&there, with).await?;
        }
        self.append(id, entry).await?;
        self.settled(id, entry).await
    }

    /// Whether `new` may be with those who are `there`, and read what they
    /// wrote who were.
    async fn may_join(&self, there: &[Dot], new: &Dot) -> Result<(), Fault> {
        let refused = |other: &Dot| {
            let detail = format!("{new} and {other} cannot share a note");
            Err(Fault::new(Code::Unreachable, detail))
        };
        let there: Vec<Dot> = there.iter().filter(|dot| *dot != new).cloned().collect();
        let one = std::slice::from_ref(new);
        let apart = self.directory.apart(&there, one).await;
        if let Some((one, other)) = apart.map_err(storage)? {
            return refused(if one == *new { &other } else { &one });
        }
        // Of who is gone it may not be known what they were.
        let kept = self.directory.kept(new, &there).await.map_err(storage)?;
        kept.first().map_or(Ok(()), refused)
    }

    /// Appends `entry` and folds what is in the logs then.
    async fn append(&self, id: &NoteId, entry: &Entry) -> Result<(), Fault> {
        let body = serde_json::to_string(entry).expect("an entry serializes");
        let (log, id) = (log_of(id), entry.id.as_str());
        self.logs.append(&log, id, &body).await.map_err(storage)
    }

    /// Whether the log holds `entry` and it counted. Not if its id is
    /// another entry's, nor if something written first made it no longer
    /// allowed.
    async fn settled(&self, id: &NoteId, entry: &Entry) -> Result<(), Fault> {
        let written = {
            let folded = self.folded();
            let note = folded.notes.get(id);
            note.and_then(|note| note.written(&entry.id).cloned())
        };
        let Some(Written { number, refused }) = written else {
            return Err(Fault::new(
                Code::Storage,
                format!("{} was written and is not in the log", entry.id),
            ));
        };
        if !self.at(id, number).await?.same(entry) {
            return Err(used(&entry.id));
        }
        refused.map_or(Ok(()), Err)
    }

    /// The entry a note's log holds under `number`.
    async fn at(&self, id: &NoteId, number: u64) -> Result<Entry, Fault> {
        let log = log_of(id);
        let rows = self.logs.store().read(&log, number - 1, 1).await;
        match rows.map_err(storage)?.first() {
            Some(row) if row.number == number => entry_of(&log, row),
            _ => Err(broken(&log, number, "it is gone")),
        }
    }

    fn folded(&self) -> impl Deref<Target = log::Folded<Folded>> + '_ {
        self.logs.folded()
    }

    async fn follow(&self) -> Result<(), Fault> {
        self.logs.follow().await.map_err(storage)
    }

    fn entry(&self, id: Id, by: &Dot, fact: Fact) -> Entry {
        Entry {
            id,
            by: by.clone(),
            at: (self.clock)(),
            fact,
        }
    }

    async fn asker<'a>(&self, me: &'a Dot, others: BTreeSet<Dot>) -> Result<Asker<'a>, Fault> {
        let others: Vec<Dot> = others.into_iter().filter(|dot| dot != me).collect();
        let mut asker = Asker {
            me,
            asked: BTreeSet::from([me.clone()]),
            kept: HashSet::new(),
            gone: HashSet::new(),
        };
        if others.is_empty() {
            return Ok(asker);
        }
        let gone = self.directory.gone(&others).await.map_err(storage)?;
        let kept = self.directory.kept(me, &others).await.map_err(storage)?;
        asker.asked.extend(others);
        asker.gone.extend(gone);
        // Whoever is gone was no one they were kept from: they could not
        // have had the note together.
        let here = kept.into_iter().filter(|dot| !asker.gone.contains(dot));
        asker.kept.extend(here);
        Ok(asker)
    }

    async fn view(&self, me: &Dot, id: &NoteId) -> Result<NoteView, Fault> {
        let view = |asker: &Asker, id: &NoteId, note: &Note| Ok(asker.view(id, note));
        self.seen(me, id, view).await
    }

    /// What `look` makes of a note, if `me` sees it.
    async fn seen<T>(
        &self,
        me: &Dot,
        id: &NoteId,
        look: impl Fn(&Asker, &NoteId, &Note) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        loop {
            let about = self.folded().about([id]);
            let asker = self.asker(me, about).await?;
            let folded = self.folded();
            // Someone may have joined it while the host was asked.
            if folded.about([id]).is_subset(&asker.asked) {
                let (id, note) = folded.note(&asker, id)?;
                return look(&asker, id, note);
            }
        }
    }

    /// A note that was just changed, as it is now. Whatever became of it
    /// since, the change was made.
    async fn now(&self, me: &Dot, id: &NoteId) -> Result<Changed, Fault> {
        match self.view(me, id).await {
            Ok(note) => Ok(Changed { note: Some(note) }),
            Err(fault) if fault.code == Code::NotFound => Ok(Changed { note: None }),
            Err(fault) => Err(fault),
        }
    }
}

impl Asker<'_> {
    /// Whether they may read what `dot` wrote, for all that is known.
    fn may_read(&self, dot: &Dot) -> bool {
        self.asked.contains(dot) && !self.kept.contains(dot)
    }

    fn brief(&self, id: &NoteId, note: &Note) -> Brief {
        let what = match note.body() {
            note::Body::Text(words) => Start::Text {
                start: words.text.chars().take(MAX_START).collect(),
            },
            note::Body::List(items) => {
                let left = || items.iter().filter(|item| item.done.is_none());
                let first = left().take(MAX_FIRST);
                Start::List {
                    items: items.len() as u32,
                    done: (items.len() - left().count()) as u32,
                    first: first.map(|item| item.words.text.clone()).collect(),
                }
            }
        };
        Brief {
            id: id.clone(),
            title: note.title().to_owned(),
            what,
            about: self.about(note),
        }
    }

    fn view(&self, id: &NoteId, note: &Note) -> NoteView {
        let item = |item: &note::Item| Item {
            id: item.id.clone(),
            text: item.words.text.clone(),
            version: item.words.version.clone(),
            done: item.done.clone().map(|(by, at)| Done { by, at }),
        };
        let what = match note.body() {
            note::Body::Text(words) => Body::Text {
                text: words.text.clone(),
                version: words.version.clone(),
            },
            note::Body::List(items) => Body::List {
                items: items.iter().map(item).collect(),
            },
        };
        NoteView {
            id: id.clone(),
            title: note.title().to_owned(),
            what,
            about: self.about(note),
        }
    }

    fn about(&self, note: &Note) -> About {
        let shared = note.shared().iter().filter(|dot| !self.gone.contains(*dot));
        let (by, at) = note.last();
        About {
            owner: note.owner().clone(),
            left: self.gone.contains(note.owner()),
            shared: shared.map(|dot| Shared { dot: dot.clone() }).collect(),
            made: note.made(),
            by: by.clone(),
            at,
        }
    }
}

impl Folded {
    /// The note, if the asker sees it.
    fn note<'a>(&'a self, asker: &Asker, id: &NoteId) -> Result<(&'a NoteId, &'a Note), Fault> {
        let (id, note) = self.notes.get_key_value(id).ok_or_else(unknown)?;
        if !note.has(asker.me) || !note.dots().all(|dot| asker.may_read(dot)) {
            return Err(unknown());
        }
        match self.broken.get(id) {
            Some(fault) => Err(fault.clone()),
            None => Ok((id, note)),
        }
    }

    /// Whether it has begun. One whose first entry does not read has, and
    /// nobody can be told more of it.
    fn begun(&self, id: &NoteId) -> Result<bool, Fault> {
        match (self.notes.contains_key(id), self.broken.get(id)) {
            (false, Some(fault)) => Err(fault.clone()),
            (begun, _) => Ok(begun),
        }
    }

    /// Those `me` has, whether they see them or not.
    fn mine(&self, me: &Dot) -> impl Iterator<Item = &NoteId> {
        self.of.get(me).into_iter().flatten()
    }

    /// How many notes `me` made and did not delete.
    fn made(&self, me: &Dot) -> usize {
        let mine = self.mine(me).filter_map(|id| self.notes.get(id));
        mine.filter(|note| note.owner() == me).count()
    }

    /// Everyone the notes are about.
    fn about<'a>(&self, ids: impl IntoIterator<Item = &'a NoteId>) -> BTreeSet<Dot> {
        let notes = ids.into_iter().filter_map(|id| self.notes.get(id));
        let dots: HashSet<&Dot> = notes.flat_map(Note::dots).collect();
        dots.into_iter().cloned().collect()
    }

    /// Folds one entry of a note's log, and what it means for those who have
    /// the note.
    fn entry(&mut self, change: u64, id: &NoteId, number: u64, entry: &Entry) -> Result<(), Fault> {
        let before = match self.notes.get_mut(id) {
            None => {
                let begun = Note::begin(number, entry)?;
                self.notes.insert(id.clone(), begun);
                BTreeSet::new()
            }
            // Left out if it is refused, and noted as that.
            Some(note) => {
                let before = note.having();
                if note.apply(number, entry).is_err() {
                    return Ok(());
                }
                before
            }
        };
        let after = self.notes[id].having();
        self.changed.insert(id.clone(), change);
        for dot in before.symmetric_difference(&after) {
            let of = self.of.entry(dot.clone()).or_default();
            if after.contains(dot) {
                of.insert(id.clone());
            } else {
                of.remove(id);
            }
            self.listed.insert(dot.clone(), change);
        }
        Ok(())
    }
}

impl Fold for Folded {
    fn newest(&self, log: &str) -> Option<u64> {
        let id = whose(log)?;
        if self.broken.contains_key(&id) {
            return None;
        }
        Some(self.notes.get(&id).map_or(0, Note::newest))
    }

    fn rows(&mut self, change: &Change, rows: &[Row]) {
        let Some(id) = whose(&change.log) else {
            return;
        };
        for row in rows {
            let entry = entry_of(&change.log, row);
            let folded = entry.and_then(|entry| {
                let folded = self.entry(change.change, &id, row.number, &entry);
                folded.map_err(|fault| broken(&change.log, row.number, fault))
            });
            if let Err(fault) = folded {
                self.broken.insert(id, fault);
                return;
            }
        }
    }
}

/// Which note's log one is, by its name.
fn whose(log: &str) -> Option<NoteId> {
    log.strip_prefix(NOTE)?.parse().ok()
}

fn log_of(id: &NoteId) -> String {
    format!("{NOTE}{id}")
}

fn place(cursor: &Cursor) -> Result<u64, Fault> {
    cursor.0.parse().map_err(|_| not_ours(cursor))
}

/// The note a list was told up to: when it was changed, and its name.
fn spot(cursor: &Cursor) -> Result<(u64, NoteId), Fault> {
    let read = || {
        let (at, id) = cursor.0.split_once('/')?;
        Some((at.parse().ok()?, id.parse().ok()?))
    };
    read().ok_or_else(|| not_ours(cursor))
}

fn spot_of(last: &Brief) -> Cursor {
    Cursor(format!("{}/{}", last.about.at, last.id))
}

fn not_ours(cursor: &Cursor) -> Fault {
    let detail = format!("{:?} is not a cursor from here", cursor.0);
    Fault::new(Code::BadRequest, detail)
}

/// Whether `view` still goes into an answer with `room` left, which it then
/// takes. The first always does, or an answer could be empty and never end.
fn fits(room: &mut usize, view: &impl Serialize, first: bool) -> bool {
    let bytes = serde_json::to_vec(view).expect("a view serializes").len();
    let fits = first || bytes <= *room;
    *room = room.saturating_sub(bytes);
    fits
}

/// What someone is told who does not see a note, there or not.
fn unknown() -> Fault {
    Fault::new(Code::NotFound, "no such note")
}

fn used(id: &Id) -> Fault {
    Fault::new(Code::Conflict, format!("{id} was used for something else"))
}

fn entry_of(log: &str, row: &Row) -> Result<Entry, Fault> {
    serde_json::from_str(&row.body).map_err(|e| broken(log, row.number, e))
}

fn storage(e: StoreError) -> Fault {
    Fault::new(Code::Storage, e.to_string())
}

/// The log holds something that was not written there from here. It is not
/// served around: what it says cannot be known.
fn broken(log: &str, number: u64, why: impl std::fmt::Display) -> Fault {
    Fault::new(Code::Storage, format!("{log}, entry {number}: {why}"))
}
