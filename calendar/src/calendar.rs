//! A calendar: its log folded, and the rules an entry is held to.
//!
//! - Whoever made a calendar owns it, for good, and organises what is on it.
//!   What was taken over from one who is gone is organised by who took it: no
//!   more of the calendar is theirs, and nobody else of the calendar has any
//!   more to do with it. The others may do what they
//!   are given to do ([`Level`]), or what everyone is, whichever is more. A
//!   dot's own calendar shows everyone when the dot is busy, until it says
//!   otherwise; any other shows nobody anything.
//! - An event is on one calendar. Whoever is invited sees all of it there,
//!   with the others invited and what they answered, and nothing else of the
//!   calendar. No longer invited, they see none of it.
//! - Who changes an event says which version of it they saw, and is refused
//!   if it is not the last ([`Fact`]).
//! - Whoever is invited answers for themselves. If the event is moved, what
//!   was answered before is no answer any more, but that of who moved it.
//! - Nobody is shown what someone wrote whom their host keeps them from, nor
//!   told of them, whoever's calendar it is on.
//! - What is said of one time of an event that repeats goes before what is
//!   said of all, for as long as the event has that time. What was not said
//!   of that one alone goes along with the event.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use jiff::ToSpan;
use jiff::civil::Date;
use kuri_dot_log::{Dot, Id};

use crate::entry::{Entry, Event, Fact, Level, Reply, What, With, check_name};
use crate::fault::{Code, Fault};
use crate::when::{Days, Span, Until};

/// How many times of one event may be changed on their own.
pub const MAX_ONCE: usize = 1000;

/// With how many one calendar may be shared.
pub const MAX_SHARED: usize = 500;

/// A calendar as its log says up to some number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    /// What it is called; `None` for a dot's own.
    name: Option<String>,
    /// Who called it that, and what its owner last did.
    named: Dot,
    owners_name: Option<String>,
    owner: Dot,
    everyone: Option<Level>,
    shared: BTreeMap<Dot, Level>,
    deleted: bool,
    events: BTreeMap<Id, Kept>,
    /// Every entry of the log by its writer's name for it.
    written: HashMap<Id, Written>,
    newest: u64,
}

/// What became of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub number: u64,
    /// Why it was left out, if it was.
    pub refused: Option<Fault>,
}

/// An event, with what was said of it since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub id: Id,
    /// Who put it there, and when.
    pub by: Dot,
    pub at: u64,
    pub event: Event,
    /// Everyone who ever changed it, and who put it there: any of what it
    /// says may be theirs.
    pub hands: BTreeSet<Dot>,
    /// The entry that last changed it, which whoever changes it next names.
    /// An answer is no change.
    pub version: Id,
    /// The number of the entry that last moved it.
    moved: u64,
    /// Its times that are not as the others.
    pub once: BTreeMap<Date, Once>,
    answers: BTreeMap<Dot, Answers>,
    /// Who took it over from the calendar's owner, if someone did.
    pub taken: Option<Dot>,
}

/// One time of an event that was changed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Once {
    /// What it is instead; none if it is not to be.
    pub what: Option<What>,
    /// The number of the entry that last moved it.
    moved: u64,
}

/// What someone answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Answers {
    all: Option<Reply>,
    /// For one time; none if it was moved after they answered.
    once: BTreeMap<Date, Option<Reply>>,
}

/// One time of an event, as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Time<'a> {
    pub event: &'a Kept,
    /// What it is, but for when: that is `span`'s.
    pub what: &'a What,
    pub span: Span,
}

/// Those an entry is about, before it or after.
#[derive(Debug, Default)]
pub(crate) struct About {
    /// Who is invited to the events it names, or took them over.
    pub invited: BTreeSet<(Id, Dot)>,
    /// Who has the calendar, being its owner or one it is shared with.
    pub has: BTreeSet<Dot>,
    /// Whether everyone may read it.
    pub open: bool,
}

/// How much of an event someone sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sight {
    /// When it is, and not what.
    Busy,
    All,
}

impl Level {
    /// How much of what is on a calendar one sees with it. Of what is private
    /// and keeps nobody busy, who only reads sees nothing at all.
    pub fn sight(self, what: &What) -> Option<Sight> {
        match self {
            Level::Write | Level::Manage => Some(Sight::All),
            Level::Read if !what.private => Some(Sight::All),
            _ if what.free => None,
            _ => Some(Sight::Busy),
        }
    }
}

fn no<T>(code: Code, detail: impl Into<String>) -> Result<T, Fault> {
    Err(Fault::new(code, detail))
}

impl Calendar {
    /// `dot`'s own calendar, before it is written of.
    pub(crate) fn own(dot: Dot) -> Calendar {
        Calendar {
            name: None,
            named: dot.clone(),
            owners_name: None,
            owner: dot,
            everyone: Some(Level::Busy),
            shared: BTreeMap::new(),
            deleted: false,
            events: BTreeMap::new(),
            written: HashMap::new(),
            newest: 0,
        }
    }

    /// The calendar that `first`, written as `number`, begins.
    pub fn begin(number: u64, first: &Entry) -> Result<Calendar, Fault> {
        let mut calendar = Calendar::own(first.by.clone());
        match &first.fact {
            Fact::Own {} => {}
            Fact::Made { name } => {
                check_name(name)?;
                calendar.name = Some(name.clone());
                calendar.owners_name = Some(name.clone());
                calendar.everyone = None;
            }
            _ => return no(Code::NotFound, "the calendar has not begun"),
        }
        let refused = None;
        calendar
            .written
            .insert(first.id.clone(), Written { number, refused });
        calendar.newest = number;
        Ok(calendar)
    }

    /// Whether `entry` would be allowed now. An entry is checked before it
    /// is written, so that hardly any is ever refused in the log.
    ///
    /// It takes everyone for someone the owner can reach. Only the host
    /// knows, and asks first.
    pub fn check(&self, entry: &Entry) -> Result<(), Fault> {
        let by = &entry.by;
        // By whom it was taken over, as what is on a dot's own calendar may be.
        let taken = |id: &Id| self.events.get(id).and_then(|kept| kept.taken.as_ref());
        let of = entry.fact.event().and_then(taken);
        if self.deleted {
            return no(Code::NotFound, "no such calendar");
        }
        match &entry.fact {
            Fact::Own {} | Fact::Made { .. } => {
                no(Code::Conflict, "the calendar has begun already")
            }
            Fact::Named { name } => {
                self.may(by, Level::Manage)?;
                if self.name.is_none() {
                    return no(Code::BadRequest, "a dot's own calendar has no name");
                }
                check_name(name)
            }
            Fact::Deleted {} => {
                self.may(by, Level::Manage)?;
                if self.name.is_none() {
                    return no(Code::BadRequest, "a dot's own calendar stays");
                }
                if *by != self.owner {
                    return no(Code::NotAllowed, "only its owner deletes a calendar");
                }
                Ok(())
            }
            Fact::Shared { with, level } => {
                self.may(by, Level::Manage)?;
                match with {
                    With::Everyone {} if *level > Some(Level::Write) => {
                        no(Code::BadRequest, "not everyone can manage a calendar")
                    }
                    With::Everyone {} => Ok(()),
                    With::Dot { dot } if *dot == self.owner => {
                        no(Code::BadRequest, "its owner may do everything already")
                    }
                    With::Dot { dot } => {
                        let new = level.is_some() && !self.shared.contains_key(dot);
                        if new && self.shared.len() >= MAX_SHARED {
                            let detail = format!("shared with {MAX_SHARED} already");
                            return no(Code::BadRequest, detail);
                        }
                        Ok(())
                    }
                }
            }
            Fact::Added { event } => {
                self.may(by, Level::Write)?;
                self.new_event(&entry.id, event, None)
            }
            Fact::Changed { event, seen, now } => {
                self.changes(by, event, seen)?;
                self.check_event(now, of)
            }
            Fact::Once {
                event,
                seen,
                on,
                now,
            } => {
                let kept = self.changes(by, event, seen)?;
                kept.repeats_on(*on)?;
                if kept.once.len() >= MAX_ONCE && !kept.once.contains_key(on) {
                    let detail = format!("{MAX_ONCE} of its times were changed on their own");
                    return no(Code::BadRequest, detail);
                }
                now.as_ref().map_or(Ok(()), What::check)
            }
            Fact::Split {
                event,
                seen,
                on,
                now,
            } => {
                let kept = self.changes(by, event, seen)?;
                kept.repeats_on(*on)?;
                if *on == kept.event.what.when.first() {
                    return no(Code::BadRequest, "it is its first time: change all of it");
                }
                now.as_ref()
                    .map_or(Ok(()), |now| self.new_event(&entry.id, now, of))
            }
            Fact::Cancelled { event, seen } => self.changes(by, event, seen).map(|_| ()),
            Fact::Answered {
                event, seen, on, ..
            } => {
                let kept = self.event(by, event)?;
                if !kept.event.guests.contains(by) {
                    return no(Code::NotAllowed, "only who is invited answers");
                }
                if let Some(on) = on {
                    kept.repeats_on(*on)?;
                }
                let moved = match on.and_then(|on| kept.once.get(&on)) {
                    Some(once) => once.moved.max(kept.moved),
                    None => kept.moved,
                };
                // What they saw is of this event, and from no earlier than
                // it was moved.
                match self.written.get(seen) {
                    Some(seen) if seen.refused.is_none() && seen.number >= moved => Ok(()),
                    _ => no(Code::Changed, "it was moved since"),
                }
            }
            Fact::HandedOver { from, to, .. } if from == to || by != to => {
                no(Code::BadRequest, "someone takes over from someone else")
            }
            Fact::HandedOver { .. } | Fact::Cleared { .. } if self.name.is_some() => no(
                Code::BadRequest,
                "what is on it goes where the calendar does",
            ),
            Fact::HandedOver { .. } => Ok(()),
            Fact::Cleared { from, .. } if by != from => {
                no(Code::BadRequest, "only what was their own is cleared away")
            }
            Fact::Cleared { .. } => Ok(()),
            Fact::Passed { from, to } if from == to || by != to => {
                no(Code::BadRequest, "someone takes over from someone else")
            }
            Fact::Passed { .. } if self.name.is_none() => {
                no(Code::BadRequest, "a dot's own calendar stays")
            }
            Fact::Passed { from, .. } if *from != self.owner => {
                no(Code::Changed, format!("it is not {from}'s"))
            }
            Fact::Passed { .. } => Ok(()),
        }
    }

    fn may(&self, dot: &Dot, level: Level) -> Result<(), Fault> {
        match self.level(dot, true) {
            Some(has) if has >= level => Ok(()),
            Some(_) => no(Code::NotAllowed, "the calendar is not shared for that"),
            None => no(Code::NotFound, "no such calendar"),
        }
    }

    /// The event, if `dot` may change it and has seen its last version.
    fn changes(&self, dot: &Dot, id: &Id, seen: &Id) -> Result<&Kept, Fault> {
        let kept = self.event(dot, id)?;
        match &kept.taken {
            Some(taken) if taken == dot => {}
            Some(_) => return no(Code::NotAllowed, "only who took it over changes it"),
            None => self
                .may(dot, Level::Write)
                .map_err(|_| Fault::new(Code::NotAllowed, "the calendar is not shared for that"))?,
        }
        if kept.version != *seen {
            return no(Code::Changed, format!("{id} was changed since"));
        }
        Ok(kept)
    }

    /// The event, if `dot` sees what it is. That something is there is not
    /// said to who sees only when: it has no name for them.
    fn event(&self, dot: &Dot, id: &Id) -> Result<&Kept, Fault> {
        let kept = self.events.get(id);
        let seen = |kept: &&Kept| self.sight(dot, true, kept, &kept.event.what);
        kept.filter(|kept| seen(kept) == Some(Sight::All))
            .ok_or_else(|| Fault::new(Code::NotFound, "no such event"))
    }

    fn new_event(&self, id: &Id, event: &Event, taken: Option<&Dot>) -> Result<(), Fault> {
        if self.written.contains_key(id) {
            return no(Code::Conflict, format!("{id} is an entry already"));
        }
        self.check_event(event, taken)
    }

    /// `taken` by whom, if it was taken over.
    fn check_event(&self, event: &Event, taken: Option<&Dot>) -> Result<(), Fault> {
        let on = taken.or(self.name.is_none().then_some(&self.owner));
        if on.is_some_and(|dot| event.guests.contains(dot)) {
            return no(Code::BadContent, "it is on the calendar of a guest");
        }
        event.check()
    }

    /// Makes the change `entry` says, written as `number`, if it is allowed
    /// where it stands. If not, only the newest number changes: the log
    /// holds the entry, and everyone who folds the log leaves it out.
    pub fn apply(&mut self, number: u64, entry: &Entry) -> Result<(), Fault> {
        debug_assert!(number > self.newest);
        self.newest = number;
        let checked = self.check(entry);
        self.written.insert(
            entry.id.clone(),
            Written {
                number,
                refused: checked.as_ref().err().cloned(),
            },
        );
        checked?;
        match &entry.fact {
            Fact::Own {} | Fact::Made { .. } => {
                unreachable!("refused by check: a calendar begins once")
            }
            Fact::Named { name } => {
                self.name = Some(name.clone());
                self.named = entry.by.clone();
                if entry.by == self.owner {
                    self.owners_name = Some(name.clone());
                }
            }
            Fact::Deleted {} => {
                self.deleted = true;
                self.events.clear();
            }
            Fact::Shared { with, level } => match (with, level) {
                (With::Everyone {}, level) => self.everyone = *level,
                (With::Dot { dot }, Some(level)) => {
                    self.shared.insert(dot.clone(), *level);
                }
                (With::Dot { dot }, None) => {
                    self.shared.remove(dot);
                }
            },
            Fact::Added { event } => self.add(number, entry, event, BTreeSet::new(), None),
            Fact::Changed { event, now, .. } => {
                let kept = self.events.get_mut(event).expect("checked");
                kept.changed(entry);
                kept.change(number, &entry.by, now);
            }
            Fact::Once { event, on, now, .. } => {
                let kept = self.events.get_mut(event).expect("checked");
                kept.changed(entry);
                kept.change_once(number, &entry.by, *on, now.as_ref());
            }
            Fact::Split { event, on, now, .. } => {
                let kept = self.events.get_mut(event).expect("checked");
                kept.changed(entry);
                kept.end_before(*on);
                let (hands, taken) = (kept.hands.clone(), kept.taken.clone());
                if let Some(now) = now {
                    self.add(number, entry, now, hands, taken);
                }
            }
            Fact::Cancelled { event, .. } => {
                self.events.remove(event);
            }
            Fact::Answered {
                event,
                seen,
                on,
                answer,
            } => {
                let seen = self.written[seen].number;
                let kept = self.events.get_mut(event).expect("checked");
                kept.answered(seen, &entry.by, *on, *answer);
            }
            Fact::HandedOver { from, to, on } => {
                let ids: Vec<Id> = self.held(from, *on).map(|kept| kept.id.clone()).collect();
                for id in ids {
                    let kept = self.events.get_mut(&id).expect("it is held");
                    kept.taken = (*to != self.owner).then(|| to.clone());
                    // Who was invited to it organises it now.
                    kept.event.guests.retain(|dot| dot != to);
                    kept.answers.remove(to);
                }
            }
            Fact::Passed { to, .. } => {
                self.owner = to.clone();
                self.shared.remove(to);
            }
            Fact::Cleared { from, on, private } => {
                let ahead = self.ahead(from, *on);
                let ahead = ahead.filter(|kept| kept.event.what.private || !private);
                let ids: BTreeSet<Id> = ahead.map(|kept| kept.id.clone()).collect();
                self.events.retain(|id, _| !ids.contains(id));
            }
        }
        Ok(())
    }

    /// Puts `event` on it, which may say what `hands` said before.
    fn add(
        &mut self,
        number: u64,
        entry: &Entry,
        event: &Event,
        mut hands: BTreeSet<Dot>,
        taken: Option<Dot>,
    ) {
        hands.insert(entry.by.clone());
        self.events.insert(
            entry.id.clone(),
            Kept {
                id: entry.id.clone(),
                by: entry.by.clone(),
                at: entry.at,
                event: event.clone(),
                hands,
                version: entry.id.clone(),
                moved: number,
                once: BTreeMap::new(),
                answers: BTreeMap::new(),
                taken,
            },
        );
    }

    /// What it is called; `None` for a dot's own.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Who called it that.
    pub fn named(&self) -> &Dot {
        &self.named
    }

    /// What its owner called it last, or whoever's it was before; `None` for
    /// a dot's own.
    pub fn owners_name(&self) -> Option<&str> {
        self.owners_name.as_deref()
    }

    pub fn owner(&self) -> &Dot {
        &self.owner
    }

    pub fn deleted(&self) -> bool {
        self.deleted
    }

    /// What everyone the owner can reach may do.
    pub fn everyone(&self) -> Option<Level> {
        self.everyone
    }

    /// With whom it is shared, and for what.
    pub fn shared(&self) -> &BTreeMap<Dot, Level> {
        &self.shared
    }

    /// The newest number folded, an entry left out included.
    pub fn newest(&self) -> u64 {
        self.newest
    }

    /// What became of the entry its writer named `id`, if there is one.
    pub fn written(&self, id: &Id) -> Option<&Written> {
        self.written.get(id)
    }

    /// What `dot` may do with the calendar, being someone the owner can
    /// reach or not. One they no longer can has lost what was shared with
    /// them, until they can again.
    pub fn level(&self, dot: &Dot, reached: bool) -> Option<Level> {
        if self.deleted {
            return None;
        }
        if *dot == self.owner {
            return Some(Level::Manage);
        }
        let shared = self.shared.get(dot).copied().max(self.everyone);
        shared.filter(|_| reached)
    }

    pub(crate) fn about(&self, id: &Id, fact: &Fact) -> About {
        let mut about = About::default();
        let invited = |kept: &Kept| -> Vec<(Id, Dot)> {
            let dots = kept.event.guests.iter().chain(&kept.taken);
            dots.map(|dot| (kept.id.clone(), dot.clone())).collect()
        };
        match fact {
            Fact::Added { .. } => {
                about
                    .invited
                    .extend(self.events.get(id).into_iter().flat_map(invited));
            }
            Fact::Changed { event, .. }
            | Fact::Once { event, .. }
            | Fact::Split { event, .. }
            | Fact::Cancelled { event, .. }
            | Fact::Answered { event, .. } => {
                let named = [event, id].into_iter().filter_map(|id| self.events.get(id));
                about.invited.extend(named.flat_map(invited));
            }
            Fact::HandedOver { from, to, .. } => {
                let theirs = |kept: &&Kept| [from, to].contains(&self.organiser(kept));
                let theirs = self.events.values().filter(theirs);
                about.invited.extend(theirs.flat_map(invited));
            }
            Fact::Cleared { from, .. } => {
                let theirs = |kept: &&Kept| self.organiser(kept) == from;
                let theirs = self.events.values().filter(theirs);
                about.invited.extend(theirs.flat_map(invited));
            }
            Fact::Deleted {} | Fact::Passed { .. } => {
                about.invited.extend(self.events.values().flat_map(invited))
            }
            _ => {}
        }
        if !fact.is_of_events() && !self.deleted {
            about.has.insert(self.owner.clone());
            about.has.extend(self.shared.keys().cloned());
            about.open = self.everyone >= Some(Level::Read);
        }
        about
    }

    /// Whom `fact`, written by `by`, brings in, and those they come to be
    /// with: who organises it, who wrote any of it, and who is invited already. The
    /// host says whether they may.
    pub(crate) fn joining(&self, by: &Dot, fact: &Fact) -> (Vec<Dot>, Vec<Dot>) {
        let guests = |id| {
            self.events
                .get(id)
                .map_or(&[][..], |k: &Kept| &k.event.guests)
        };
        let (there, new): (&[Dot], &[Dot]) = match fact {
            Fact::Added { event } => (&[], &event.guests),
            Fact::Changed { event, now, .. } => (guests(event), &now.guests),
            Fact::Split {
                event,
                now: Some(now),
                ..
            } => (guests(event), &now.guests),
            Fact::Shared {
                with: With::Dot { dot },
                level: Some(_),
            } if !self.shared.contains_key(dot) => (&[], std::slice::from_ref(dot)),
            _ => (&[], &[]),
        };
        let mut with: BTreeSet<&Dot> = there.iter().filter(|dot| new.contains(dot)).collect();
        let named = fact.event().and_then(|id| self.events.get(id));
        with.extend([named.map_or(&self.owner, |kept| self.organiser(kept)), by]);
        let hands = named.into_iter().flat_map(|kept| &kept.hands);
        // One who is brought in is asked about as the others are.
        with.extend(hands.filter(|dot| !new.contains(dot)));
        let new = new
            .iter()
            .filter(|dot| !with.contains(dot))
            .cloned()
            .collect();
        (with.into_iter().cloned().collect(), new)
    }

    pub(crate) fn event_named(&self, id: &Id) -> Option<&Kept> {
        self.events.get(id)
    }

    /// Every event on it, whoever may see it. One that was taken over is not
    /// on it any more, but on the own calendar of who took it.
    pub fn events(&self) -> impl Iterator<Item = &Kept> {
        self.events.values().filter(|kept| kept.taken.is_none())
    }

    /// Who organises the event: the calendar's owner, or who took it over.
    pub fn organiser<'a>(&'a self, kept: &'a Kept) -> &'a Dot {
        kept.taken.as_ref().unwrap_or(&self.owner)
    }

    /// What someone who takes over from `from` gets: see
    /// [`Fact::HandedOver`].
    pub(crate) fn held<'a>(&'a self, from: &'a Dot, on: Date) -> impl Iterator<Item = &'a Kept> {
        let ahead = self.ahead(from, on);
        ahead.filter(|kept| !kept.event.guests.is_empty())
    }

    /// What `from` organises here that has a time ending on `on` or later.
    pub(crate) fn ahead<'a>(&'a self, from: &'a Dot, on: Date) -> impl Iterator<Item = &'a Kept> {
        let events = self.events.values();
        events.filter(move |kept| self.organiser(kept) == from && kept.goes_on(on))
    }

    /// How much `dot` sees of the event, or of one time of it that is
    /// `what`; none if not even that it is there. Whether they are `reached`
    /// is of who organises it.
    pub fn sight(&self, dot: &Dot, reached: bool, kept: &Kept, what: &What) -> Option<Sight> {
        if reached && kept.event.guests.contains(dot) || kept.taken.as_ref() == Some(dot) {
            return Some(Sight::All);
        }
        if kept.taken.is_some() {
            return None;
        }
        self.level(dot, reached)?.sight(what)
    }
}

impl Kept {
    /// Everyone it says anything of or from: who wrote it, who is invited
    /// and who took it over.
    pub(crate) fn dots(&self) -> impl Iterator<Item = &Dot> {
        let hands = self.hands.iter();
        hands.chain(&self.event.guests).chain(&self.taken)
    }

    /// Whether it has a time that ends on `day` or later, where it is.
    fn goes_on(&self, day: Date) -> bool {
        let Event { what, repeat, .. } = &self.event;
        let mut dates = what.when.ending_from(repeat.as_ref(), day);
        let mut once = self.once.values().filter_map(|once| once.what.as_ref());
        once.any(|what| what.when.ending_from(None, day).next().is_some())
            || dates.any(|date| !self.once.contains_key(&date))
    }

    /// That it repeats, and has a time that was to begin on that date.
    fn repeats_on(&self, on: Date) -> Result<(), Fault> {
        let Some(repeat) = &self.event.repeat else {
            return no(Code::BadRequest, "it does not repeat");
        };
        if !self.event.what.when.has(Some(repeat), on) {
            return no(Code::NotFound, format!("it has no time on {on}"));
        }
        Ok(())
    }

    fn changed(&mut self, by: &Entry) {
        self.version = by.id.clone();
        self.hands.insert(by.by.clone());
    }

    fn change(&mut self, number: u64, by: &Dot, now: &Event) {
        let moved = now.what.when != self.event.what.when || now.repeat != self.event.repeat;
        let was = std::mem::replace(&mut self.event, now.clone());
        if moved {
            self.moved = number;
            self.answers.retain(|dot, _| dot == by);
        }
        let Kept {
            event,
            once,
            answers,
            ..
        } = self;
        let guests: BTreeSet<&Dot> = event.guests.iter().collect();
        answers.retain(|dot, _| guests.contains(dot));
        let still =
            |on: &Date| event.repeat.is_some() && event.what.when.has(event.repeat.as_ref(), *on);
        once.retain(|on, _| still(on));
        for (on, once) in once.iter_mut() {
            if let Some(what) = &mut once.what {
                what.follow(&was.what, &event.what, *on);
            }
        }
        for answers in answers.values_mut() {
            answers.once.retain(|on, _| still(on));
        }
    }

    fn change_once(&mut self, number: u64, by: &Dot, on: Date, now: Option<&What>) {
        let was = match self.once.get(&on) {
            Some(once) => once.what.as_ref().map(|what| what.when.clone()),
            None => self.event.what.when.on(on),
        };
        let moved = now.is_some_and(|now| Some(&now.when) != was.as_ref());
        let before = self.once.get(&on).map_or(self.moved, |once| once.moved);
        self.once.insert(
            on,
            Once {
                what: now.cloned(),
                moved: if moved { number } else { before },
            },
        );
        if moved {
            for (_, answers) in self.answers.iter_mut().filter(|(dot, _)| *dot != by) {
                answers.once.insert(on, None);
            }
        }
    }

    /// Ends it before its time that was to begin on that date.
    fn end_before(&mut self, on: Date) {
        if let Some(repeat) = &mut self.event.repeat {
            let last = on.saturating_sub(1.day());
            repeat.until = Some(Until::Date { last });
        }
        self.once.retain(|date, _| *date < on);
        for answers in self.answers.values_mut() {
            answers.once.retain(|date, _| *date < on);
        }
    }

    fn answered(&mut self, seen: u64, by: &Dot, on: Option<Date>, answer: Reply) {
        let answers = self.answers.entry(by.clone()).or_default();
        match on {
            Some(on) => {
                answers.once.insert(on, Some(answer));
            }
            None => {
                answers.all = Some(answer);
                // All its times as they saw it: not those moved since.
                let once = &self.once;
                answers.once.clear();
                for (on, _) in once.iter().filter(|(_, once)| once.moved > seen) {
                    answers.once.insert(*on, None);
                }
            }
        }
    }

    /// What `dot` answered, for all its times or for one.
    pub fn answer(&self, dot: &Dot, on: Option<Date>) -> Option<Reply> {
        let answers = self.answers.get(dot)?;
        match on.and_then(|on| answers.once.get(&on)) {
            Some(answer) => *answer,
            None => answers.all,
        }
    }

    /// What it is at its time that was to begin on that date; none if it has
    /// no such time.
    pub fn at(&self, on: Date) -> Option<What> {
        if let Some(once) = self.once.get(&on) {
            return once.what.clone();
        }
        let Event { what, repeat, .. } = &self.event;
        if !what.when.has(repeat.as_ref(), on) {
            return None;
        }
        Some(What {
            when: what.when.on(on)?,
            ..what.clone()
        })
    }

    /// Its times that are on those days, in no order.
    pub fn times<'a>(&'a self, days: &Days) -> Vec<Time<'a>> {
        let what = &self.event.what;
        let mut times: Vec<Time> = what
            .when
            .times(self.event.repeat.as_ref(), days)
            .into_iter()
            .filter(|span| !self.once.contains_key(&span.on))
            .map(|span| Time {
                event: self,
                what,
                span,
            })
            .collect();
        // One that was moved may come from days that were not asked for.
        for (on, once) in &self.once {
            if let Some(what) = &once.what
                && let Some(span) = what.when.clone().span(*on, days)
            {
                times.push(Time {
                    event: self,
                    what,
                    span,
                });
            }
        }
        times
    }
}
