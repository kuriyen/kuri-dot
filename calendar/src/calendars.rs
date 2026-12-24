//! Calendars over a [`Store`]: what is asked, checked against the rules,
//! written to a log, and answered from the logs.
//!
//! **What a dot is invited to is on its own calendar too.** Whoever that is
//! shared with sees it as they see the rest of it; to change it they need
//! the calendar it was made on. So is what a dot took over, which it alone
//! changes.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Deref;
use std::sync::Arc;

use jiff::ToSpan;
use jiff::civil::Date;
use kuri_dot_log::folded::{self as log, Fold, Logs};
use kuri_dot_log::store::{Change as Moved, Row, Store, StoreError};
use kuri_dot_log::{Directory, Dot, Id};
use serde::Serialize;

use crate::api::{self, *};
use crate::calendar::{Calendar, Kept, Sight, Time, Written};
use crate::entry::{Entry, Fact, Level, Reply, What};
use crate::fault::{Code, Fault};
use crate::id::CalendarId;
use crate::when::{Days, When, Zones};

/// The most days in one answer: a quarter, with the weeks around it.
pub const MAX_DAYS: i32 = 100;

/// The most days, and dots, that are asked of at once when they are busy,
/// and the most times in the answer.
pub const MAX_BUSY_DAYS: i32 = 35;
pub const MAX_DOTS: usize = 50;
const MAX_BUSY: usize = 8000;

/// The most times in one answer.
pub const MAX_TIMES: usize = 1000;

/// The most calendars that are asked for by name at once, and the most that
/// one dot makes.
pub const MAX_ASKED: usize = 200;
pub const MAX_MADE: usize = 100;

/// The most bytes of times or calendars in one answer, as JSON. What would go
/// over it waits for the next. A transport's frame must hold it.
pub const MAX_ANSWER: usize = 512 * 1024;

/// The entry that begins a dot's own calendar.
const BEGIN: &str = "begin";

const CALENDAR: &str = "calendar/";

/// Calendars, for a host that has proved who is asking: the `me` of every
/// method is never something a request says of itself.
pub struct Calendars {
    /// Every log folded, brought up to the store's newest change at each
    /// request. A store may have other writers than this one.
    logs: Logs<Folded>,
    directory: Arc<dyn Directory>,
    zones: Zones,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

impl std::fmt::Debug for Calendars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Calendars").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Folded {
    calendars: HashMap<CalendarId, Calendar>,
    /// Those whose log holds something that does not read, and why. They are
    /// set aside as far as they were folded, and nobody else's is held up.
    broken: HashMap<CalendarId, Fault>,
    /// The latest change to what is on each, a dot's own with what the dot is
    /// invited to.
    changed: HashMap<CalendarId, u64>,
    /// Those a dot made, or that are shared with it by name.
    of: HashMap<Dot, BTreeSet<CalendarId>>,
    /// Those made that everyone may read.
    open: BTreeSet<CalendarId>,
    /// What a dot is invited to, or took over.
    invited: HashMap<Dot, BTreeSet<(CalendarId, Id)>>,
    /// The latest change to which calendars a dot has and what they are to
    /// it; and to those everyone has.
    listed: HashMap<Dot, u64>,
    listed_to_all: u64,
}

/// What is new for someone who follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updates {
    /// A [`Told::Changed`], if something is.
    pub told: Option<Told>,
    /// Where to go on.
    pub after: Cursor,
}

/// What someone who is gone left to be taken over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// The events that others are invited to and that are not over, but for
    /// those on a calendar they made.
    pub events: usize,
    /// How many of these are private.
    pub private: usize,
    /// The calendars they made, or that were passed to them.
    pub calendars: usize,
}

impl std::iter::Sum for Held {
    fn sum<I: Iterator<Item = Held>>(all: I) -> Held {
        all.fold(Held::default(), |a, b| Held {
            events: a.events + b.events,
            private: a.private + b.private,
            calendars: a.calendars + b.calendars,
        })
    }
}

/// What someone who is gone left on one calendar: that itself, or events.
struct Theirs {
    id: CalendarId,
    from: Dot,
    held: Held,
    /// Everyone who is on it with what is left: who wrote any of it, who is
    /// invited, and if it is the calendar itself, with whom it is shared.
    dots: BTreeSet<Dot>,
    /// Who else manages it, if it is the calendar itself.
    managers: Vec<Dot>,
}

/// Who asks, and what those who matter to the answer are to them.
struct Asker<'a> {
    me: &'a Dot,
    /// Those they may be with.
    reached: HashSet<Dot>,
    /// Those they may be told of, and see the words of: all they are not
    /// kept from. Someone who is gone may be one.
    known: HashSet<Dot>,
    /// Those who are gone, and may have been kept from them.
    lost: HashSet<Dot>,
    /// Those who are gone and whose invitations stand.
    left: HashSet<Dot>,
}

/// One time that is on a calendar the asker looks at.
struct Found<'a> {
    on: &'a CalendarId,
    home: &'a CalendarId,
    time: Time<'a>,
    sight: Sight,
}

impl Calendars {
    /// Calendars over `store`, with `clock` for the time in Unix
    /// milliseconds.
    pub fn new(
        store: Arc<dyn Store>,
        directory: Arc<dyn Directory>,
        zones: Zones,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Calendars {
        Calendars {
            logs: Logs::new(store),
            directory,
            zones,
            clock: Box::new(clock),
        }
    }

    /// `me`'s calendars, or some dots' own.
    pub async fn list(&self, me: &Dot, ask: List) -> Result<api::Calendars, Fault> {
        self.follow().await?;
        let ids = match ask.of {
            None => self.folded().mine(me),
            Some(dots) => {
                few("dots", dots.len(), MAX_DOTS)?;
                let own: BTreeSet<CalendarId> = dots.iter().map(CalendarId::own).collect();
                own.into_iter().collect()
            }
        };
        let owners = self.folded().owners(&ids);
        let asker = self.asker(me, owners).await?;
        let from = match &ask.after {
            None => 0,
            Some(after) => {
                let there = ids.iter().position(|id| id == after);
                there.map_or_else(|| Err(not_ours(after.as_str())), |n| Ok(n + 1))?
            }
        };
        let folded = self.folded();
        let mut calendars: Vec<CalendarView> = Vec::new();
        let mut next = None;
        let mut room = MAX_ANSWER;
        for id in &ids[from..] {
            let Ok(mut view) = folded.view(&asker, id) else {
                continue;
            };
            view.shared = None;
            if !fits(&mut room, &view, calendars.is_empty()) {
                next = calendars.last().map(|last| last.id.clone());
                break;
            }
            calendars.push(view);
        }
        Ok(api::Calendars { calendars, next })
    }

    /// One calendar.
    pub async fn look(&self, me: &Dot, ask: Look) -> Result<CalendarView, Fault> {
        self.follow().await?;
        self.view(me, &ask.calendar).await
    }

    /// Makes a calendar.
    pub async fn make(&self, me: &Dot, ask: Make) -> Result<CalendarView, Fault> {
        let id = CalendarId::made(me, &ask.id);
        let entry = self.entry(ask.id, me, Fact::Made { name: ask.name });
        self.follow().await?;
        let (begun, made) = {
            let folded = self.folded();
            (folded.begun(&id)?, folded.made(me))
        };
        if !begun {
            Calendar::begin(1, &entry)?;
            few("calendars of one dot's", made + 1, MAX_MADE)?;
            self.append(&id, &entry).await?;
        }
        self.settled(&id, &entry).await?;
        self.view(me, &id).await
    }

    /// Calls a calendar something else.
    pub async fn name(&self, me: &Dot, ask: Name) -> Result<CalendarView, Fault> {
        let entry = self.entry(ask.id, me, Fact::Named { name: ask.name });
        self.write(&ask.calendar, &entry).await?;
        self.view(me, &ask.calendar).await
    }

    /// Shares a calendar, or no longer.
    pub async fn share(&self, me: &Dot, ask: Share) -> Result<CalendarView, Fault> {
        let fact = Fact::Shared {
            with: ask.with,
            level: ask.level,
        };
        let entry = self.entry(ask.id, me, fact);
        self.write(&ask.calendar, &entry).await?;
        self.view(me, &ask.calendar).await
    }

    /// Does away with a calendar.
    pub async fn delete(&self, me: &Dot, ask: Delete) -> Result<Deleted, Fault> {
        let entry = self.entry(ask.id, me, Fact::Deleted {});
        self.write(&ask.calendar, &entry).await?;
        Ok(Deleted {})
    }

    /// What is on, on some days.
    pub async fn between(&self, me: &Dot, ask: Between) -> Result<Times, Fault> {
        let days = self.days(ask.first, ask.last, &ask.zone, MAX_DAYS)?;
        self.follow().await?;
        let (ids, others) = {
            let folded = self.folded();
            let ids = match &ask.calendars {
                None => folded.mine(me),
                Some(ids) => {
                    few("calendars", ids.len(), MAX_ASKED)?;
                    ids.clone()
                }
            };
            let others = folded.others(&ids);
            (ids, others)
        };
        let asker = self.asker(me, others).await?;
        let folded = self.folded();
        let mut found: HashMap<(&CalendarId, &Id, Date), Found> = HashMap::new();
        for id in &ids {
            if ask.calendars.is_some() {
                folded.calendar(&asker, id)?;
            }
            for one in folded.on(&asker, id, &days) {
                // On more than one of them, it is told of once: where most is
                // seen of it, and rather where it was made.
                let rank = |one: &Found| (one.sight, one.on == one.home);
                let key = (one.home, &one.time.event.id, one.time.span.on);
                match found.get(&key) {
                    Some(there) if rank(there) >= rank(&one) => {}
                    _ => drop(found.insert(key, one)),
                }
            }
        }
        let mut found: Vec<((&CalendarId, &Id, Date), Found)> = found.into_iter().collect();
        found.sort_by_cached_key(|(key, one)| {
            let span = &one.time.span;
            let timed = matches!(span.when, When::Timed { .. });
            (span.start, timed, span.end, *key)
        });
        let from = ask.from as usize;
        let mut times = Vec::new();
        let mut next = None;
        let mut room = MAX_ANSWER;
        for (n, (_, one)) in found.iter().enumerate().skip(from) {
            let view = folded.time(&asker, one);
            if times.len() == MAX_TIMES || !fits(&mut room, &view, times.is_empty()) {
                next = Some(n as u32);
                break;
            }
            times.push(view);
        }
        Ok(Times { times, next })
    }

    /// When some dots are busy.
    pub async fn busy(&self, me: &Dot, ask: Busy) -> Result<BusyTimes, Fault> {
        let days = self.days(ask.first, ask.last, &ask.zone, MAX_BUSY_DAYS)?;
        few("dots", ask.dots.len(), MAX_DOTS)?;
        self.follow().await?;
        let asker = self.asker(me, ask.dots.iter().cloned().collect()).await?;
        let folded = self.folded();
        let mut room = MAX_BUSY;
        let mut dots = Vec::with_capacity(ask.dots.len());
        for dot in ask.dots {
            let own = CalendarId::own(&dot);
            // Whoever sees anything of it sees this.
            let busy = folded.calendar(&asker, &own).ok();
            let busy = busy.map(|_| folded.busy(&dot, &own, &days));
            let many = busy.as_ref().map_or(0, Vec::len);
            let Some(left) = room.checked_sub(many) else {
                return Err(Fault::new(
                    Code::BadRequest,
                    "too much at once: ask of fewer days or dots",
                ));
            };
            room = left;
            dots.push(BusyDot { dot, busy });
        }
        Ok(BusyTimes { dots })
    }

    /// One event.
    pub async fn get(&self, me: &Dot, ask: Get) -> Result<EventView, Fault> {
        self.follow().await?;
        self.event(me, &ask.calendar, &ask.event, ask.on).await
    }

    /// Up to `most`, and to [`MAX_TIMES`], of the events that `me` finds on the calendars [`List`]
    /// gives them and among what they are invited to, by what `holds` says of
    /// what one is: only those they see all of, the one that begins last coming
    /// first. Where that holds of one time alone and not of the event, it is
    /// answered as on the first such time.
    ///
    /// For a host that lets a dot search. `holds` is asked of more than `me`
    /// sees, and is to tell nobody.
    pub async fn find(
        &self,
        me: &Dot,
        holds: impl Fn(&What) -> bool,
        most: usize,
    ) -> Result<Vec<EventView>, Fault> {
        self.follow().await?;
        let most = most.min(MAX_TIMES);
        let there = self.folded().holding(me, holds);
        let mut found = Vec::new();
        for some in there.chunks(most.max(1)) {
            let others = {
                let folded = self.folded();
                let there = some.iter().filter_map(|(_, id, event, _)| {
                    let calendar = folded.calendars.get(id)?;
                    Some((calendar.owner(), calendar.event_named(event)?))
                });
                there
                    .flat_map(|(owner, kept)| std::iter::once(owner).chain(kept.dots()))
                    .cloned()
                    .collect()
            };
            let asker = self.asker(me, others).await?;
            let folded = self.folded();
            for (_, id, event, on) in some {
                if found.len() == most {
                    return Ok(found);
                }
                found.extend(folded.event(&asker, id, event, *on).ok());
            }
        }
        Ok(found)
    }

    /// Puts an event on a calendar.
    pub async fn add(&self, me: &Dot, ask: Add) -> Result<EventView, Fault> {
        let entry = self.entry(ask.id, me, Fact::Added { event: ask.event });
        self.write(&ask.calendar, &entry).await?;
        self.event(me, &ask.calendar, &entry.id, None).await
    }

    /// Changes an event, all of it or some of its times.
    pub async fn change(&self, me: &Dot, ask: Change) -> Result<Changed, Fault> {
        let Change { event, seen, .. } = ask;
        let (now, fact) = match ask.to {
            To::All { now } => (event.clone(), Fact::Changed { event, seen, now }),
            To::One { on, now } => {
                let now = Some(now);
                let id = event.clone();
                (
                    id,
                    Fact::Once {
                        event,
                        seen,
                        on,
                        now,
                    },
                )
            }
            To::From { on, now } => {
                let now = Some(now);
                (
                    ask.id.clone(),
                    Fact::Split {
                        event,
                        seen,
                        on,
                        now,
                    },
                )
            }
        };
        self.changing(me, &ask.calendar, ask.id, fact, &now).await
    }

    /// Calls an event off, all of it or some of its times.
    pub async fn cancel(&self, me: &Dot, ask: Cancel) -> Result<Changed, Fault> {
        let Cancel { event, seen, .. } = ask;
        let id = event.clone();
        let now = None;
        let fact = match ask.which {
            Which::All {} => Fact::Cancelled { event, seen },
            Which::One { on } => Fact::Once {
                event,
                seen,
                on,
                now,
            },
            Which::From { on } => Fact::Split {
                event,
                seen,
                on,
                now: None,
            },
        };
        self.changing(me, &ask.calendar, ask.id, fact, &id).await
    }

    /// Answers an invitation.
    pub async fn answer(&self, me: &Dot, ask: Answer) -> Result<Changed, Fault> {
        let id = ask.event.clone();
        let fact = Fact::Answered {
            event: ask.event,
            seen: ask.seen,
            on: ask.on,
            answer: ask.answer,
        };
        self.changing(me, &ask.calendar, ask.id, fact, &id).await
    }

    /// What [`Calendars::hand_over`] would hand over.
    pub async fn held(&self, from: &Dot, on: Date) -> Result<Held, Fault> {
        self.follow().await?;
        Ok(self.folded().held(from, on).iter().map(|a| a.held).sum())
    }

    /// Gives `to` the calendars that `from` made, with all that is on them,
    /// and makes `to` the organiser of what else `from` organises: all that
    /// others are invited to and that has a time ending on `on` or later.
    /// Nothing else of `from`'s is told or given. Answers what there was.
    ///
    /// Not for a dot to ask: the host does, once `from` is gone, and says
    /// who takes over; while `from` is there it is refused. Each calendar is
    /// written to by itself, and one that fails does not keep the others from
    /// it: then the answer is why, what could be handed over is, and
    /// [`Calendars::held`] says how much is left, for which to ask again.
    pub async fn hand_over(&self, id: Id, from: &Dot, to: &Dot, on: Date) -> Result<Held, Fault> {
        if from == to {
            let why = "someone takes over from someone else";
            return Err(Fault::new(Code::BadRequest, why));
        }
        self.gone(from).await?;
        self.follow().await?;
        let mut held = self.folded().held(from, on);
        held.retain(|a| a.held != Held::default());
        let mut there: BTreeSet<&Dot> = held.iter().flat_map(|a| &a.dots).collect();
        there.insert(from);
        if let Some((one, other)) = self.apart(there, to).await? {
            return Err(Fault::new(
                Code::Unreachable,
                format!("{one} and {other} cannot be on one calendar"),
            ));
        }
        let says = held.into_iter().map(|a| {
            let (from, to) = (from.clone(), to.clone());
            let fact = match a.held.calendars {
                0 => Fact::HandedOver { from, to, on },
                _ => Fact::Passed { from, to },
            };
            (a, fact)
        });
        self.say(&id, says.collect()).await
    }

    /// Does away with what [`Calendars::hand_over`] would hand over, and with
    /// what else is to come on `from`'s own calendar. What is over there stays
    /// as it was. A calendar that `from` made is deleted, and with it what is
    /// over on it; but not one that someone else manages: it is theirs then,
    /// the first of them by name who may be with all who are on it. With
    /// `private`, only the events on no calendar that `from` made go,
    /// and of those only the private ones.
    ///
    /// It is the host's to say, as handing over is, and what of it fails is
    /// told as there.
    pub async fn clear(&self, id: Id, from: &Dot, on: Date, private: bool) -> Result<Held, Fault> {
        self.gone(from).await?;
        self.follow().await?;
        let mut says = Vec::new();
        let held = self.folded().held(from, on);
        for mut a in held {
            let from = from.clone();
            if a.held.calendars == 0 {
                if private {
                    a.held.events = a.held.private;
                }
                if private && a.held.private == 0 {
                    continue;
                }
                says.push((a, Fact::Cleared { from, on, private }));
                continue;
            }
            if private {
                continue;
            }
            let mut fact = Fact::Deleted {};
            for to in &a.managers {
                if self.apart(a.dots.iter().collect(), to).await?.is_none() {
                    let to = to.clone();
                    fact = Fact::Passed { from, to };
                    break;
                }
            }
            says.push((a, fact));
        }
        self.say(&id, says).await
    }

    /// Refuses while `dot` is there: what they called is theirs.
    async fn gone(&self, dot: &Dot) -> Result<(), Fault> {
        let gone = self.directory.gone(std::slice::from_ref(dot)).await;
        if gone.map_err(storage)?.is_empty() {
            let why = format!("{dot} is there, and what they called is theirs");
            return Err(Fault::new(Code::NotAllowed, why));
        }
        Ok(())
    }

    /// Whether `to` may not be with those `there`, and who with whom.
    async fn apart(
        &self,
        mut there: BTreeSet<&Dot>,
        to: &Dot,
    ) -> Result<Option<(Dot, Dot)>, Fault> {
        there.remove(to);
        let there: Vec<Dot> = there.into_iter().cloned().collect();
        let new = std::slice::from_ref(to);
        self.directory.apart(&there, new).await.map_err(storage)
    }

    /// Writes for the host what becomes of each, as `id`: for whoever is
    /// gone, or for who takes it over. Answers what was done, if all was.
    async fn say(&self, id: &Id, says: Vec<(Theirs, Fact)>) -> Result<Held, Fault> {
        let (mut all, mut failed) = (Vec::new(), None);
        for (a, fact) in says {
            let by = match &fact {
                Fact::HandedOver { to, .. } | Fact::Passed { to, .. } => to,
                _ => &a.from,
            };
            let entry = self.entry(id.clone(), &by.clone(), fact);
            let done = async {
                self.append(&a.id, &entry).await?;
                self.settled(&a.id, &entry).await
            };
            match done.await {
                Ok(()) => all.push(a.held),
                Err(fault) => failed = failed.or(Some(fault)),
            }
        }
        failed.map_or_else(|| Ok(all.into_iter().sum()), Err)
    }

    /// Writes `fact` and answers with the event as it is then.
    async fn changing(
        &self,
        me: &Dot,
        calendar: &CalendarId,
        request: Id,
        fact: Fact,
        event: &Id,
    ) -> Result<Changed, Fault> {
        let entry = self.entry(request, me, fact);
        self.write(calendar, &entry).await?;
        // Whatever became of it since, this was done.
        match self.event(me, calendar, event, None).await {
            Ok(event) => Ok(Changed { event: Some(event) }),
            Err(fault) if fault.code == Code::NotFound => Ok(Changed { event: None }),
            Err(fault) => Err(fault),
        }
    }

    /// What changed of `me`'s calendars after a cursor of this method's;
    /// without one, nothing, and the cursor of now.
    pub async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<Updates, Fault> {
        let after = after.map(place).transpose()?;
        // Everyone who follows asks at every change, and what is folded
        // already is news enough: whoever has been told of that asks again.
        let news = after.is_some_and(|after| after < self.folded().change);
        if !news {
            self.follow().await?;
        }
        let (now, ids, owners, list) = {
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
            let mut ids = folded.mine(me);
            ids.retain(|id| folded.changed.get(id).is_some_and(|change| *change > after));
            let listed = folded.listed.get(me).copied().unwrap_or(0);
            let list = listed.max(folded.listed_to_all) > after;
            let owners = folded.owners(&ids);
            (now, ids, owners, list)
        };
        let asker = self.asker(me, owners).await?;
        let calendars: Vec<CalendarId> = {
            let folded = self.folded();
            let seen = ids
                .into_iter()
                .filter(|id| folded.level(&asker, id).is_some());
            seen.collect()
        };
        let cursor = now.clone();
        let told = (list || !calendars.is_empty()).then_some(Told::Changed {
            calendars,
            list,
            cursor,
        });
        Ok(Updates { told, after: now })
    }

    /// Answers once anything at all, `me`'s or not, may have changed after a
    /// cursor of [`Calendars::updates`], as [`Store::changed`] does.
    pub async fn changed(&self, after: &Cursor) -> Result<(), Fault> {
        let after = place(after)?;
        self.logs.store().changed(after).await.map_err(storage)
    }

    /// Writes `entry` on a calendar there is, once however often it is sent,
    /// if it is allowed.
    async fn write(&self, id: &CalendarId, entry: &Entry) -> Result<(), Fault> {
        let me = &entry.by;
        self.follow().await?;
        let (written, others) = {
            let folded = self.folded();
            let calendar = folded.known(id).ok_or_else(unknown)?;
            let about = entry.fact.event().and_then(|id| calendar.event_named(id));
            let mut others = BTreeSet::from([calendar.owner().clone()]);
            others.extend(about.into_iter().flat_map(Kept::dots).cloned());
            (calendar.written(&entry.id).cloned(), others)
        };
        // Sent again, perhaps by one who sees nothing here any more.
        if let Some(Written { number, refused }) = &written
            && self.at(id, *number).await?.same(entry)
        {
            return refused.clone().map_or(Ok(()), Err);
        }
        let asker = self.asker(me, others).await?;
        let (begun, there, new) = {
            let folded = self.folded();
            let calendar = folded.known(id).ok_or_else(unknown)?;
            let about = entry.fact.event().and_then(|id| calendar.event_named(id));
            let answers = matches!(entry.fact, Fact::Answered { .. });
            // To someone their host keeps apart from who organises it nothing
            // is there, whoever invited them.
            let organiser = about.map_or(calendar.owner(), |kept| calendar.organiser(kept));
            if !asker.reached.contains(organiser) {
                let invited = about.is_some_and(|kept| kept.event.guests.contains(me));
                if !asker.left.contains(organiser) || !invited {
                    return Err(unknown());
                }
                if !answers {
                    return Err(Fault::new(
                        Code::NotAllowed,
                        "who organised it is gone, and nobody has taken it over",
                    ));
                }
            }
            if written.is_some() {
                // Someone outside learns nothing, not even that an id is
                // taken.
                folded.calendar(&asker, id)?;
                return Err(used(&entry.id));
            }
            // To who has nothing of it, it is as if it were not there.
            let has = asker.level(&calendar).is_some();
            if about.is_some_and(|kept| !asker.sees(&calendar, kept)) {
                return Err(if has { no_event() } else { unknown() });
            }
            calendar.check(entry).map_err(|fault| match fault.code {
                Code::NotFound if !has => unknown(),
                _ => fault,
            })?;
            // What they wrote would be before someone who is not to see it.
            if !answers && about.is_some_and(|kept| !asker.may_change(kept)) {
                return Err(Fault::new(
                    Code::NotAllowed,
                    "someone is invited to it whom you may not be with",
                ));
            }
            if let Some(fault) = folded.broken.get(id) {
                return Err(fault.clone());
            }
            let (there, new) = calendar.joining(me, &entry.fact);
            (folded.calendars.contains_key(id), there, new)
        };
        if let Some(When::Timed { zone, .. }) = entry.fact.when() {
            self.zones.check(zone)?;
        }
        if !new.is_empty()
            && let Some((one, other)) = self.directory.apart(&there, &new).await.map_err(storage)?
        {
            return Err(Fault::new(
                Code::Unreachable,
                format!("{one} and {other} cannot be on one calendar"),
            ));
        }
        if !begun {
            let begin = Entry {
                id: BEGIN.parse()?,
                fact: Fact::Own {},
                ..entry.clone()
            };
            self.append(id, &begin).await?;
        }
        self.append(id, entry).await?;
        self.settled(id, entry).await
    }

    /// Appends `entry` and folds what is in the logs then.
    async fn append(&self, id: &CalendarId, entry: &Entry) -> Result<(), Fault> {
        let body = serde_json::to_string(entry).expect("an entry serializes");
        let (log, id) = (log_of(id), entry.id.as_str());
        self.logs.append(&log, id, &body).await.map_err(storage)
    }

    /// Whether the log holds `entry` and it counted. Not if its id is
    /// another entry's, nor if something written first made it no longer
    /// allowed.
    async fn settled(&self, id: &CalendarId, entry: &Entry) -> Result<(), Fault> {
        let written = {
            let folded = self.folded();
            let calendar = folded.calendars.get(id);
            calendar.and_then(|c| c.written(&entry.id).cloned())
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

    /// The entry a calendar's log holds under `number`.
    async fn at(&self, id: &CalendarId, number: u64) -> Result<Entry, Fault> {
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

    fn days(&self, first: Date, last: Date, zone: &str, most: i32) -> Result<Days, Fault> {
        let days = Days::new(&self.zones, first, last, zone)?;
        if first.saturating_add(most.days()) <= last {
            let detail = format!("from {first} to {last}: at most {most} days");
            return Err(Fault::new(Code::BadRequest, detail));
        }
        Ok(days)
    }

    async fn asker<'a>(&self, me: &'a Dot, others: BTreeSet<Dot>) -> Result<Asker<'a>, Fault> {
        let others: Vec<Dot> = others.into_iter().filter(|dot| dot != me).collect();
        let mut asker = Asker {
            me,
            reached: HashSet::from([me.clone()]),
            known: HashSet::from([me.clone()]),
            lost: HashSet::new(),
            left: HashSet::new(),
        };
        if others.is_empty() {
            return Ok(asker);
        }
        let directory = &self.directory;
        let reached = directory.reached(me, &others).await.map_err(storage)?;
        asker.reached.extend(reached);
        let kept = directory.kept(me, &others).await.map_err(storage)?;
        if !kept.is_empty() {
            asker.lost = directory
                .gone(&kept)
                .await
                .map_err(storage)?
                .into_iter()
                .collect();
        }
        let known = others.into_iter().filter(|dot| !kept.contains(dot));
        asker.known.extend(known);
        let away = asker.known.difference(&asker.reached);
        let away: Vec<Dot> = away.cloned().collect();
        if !away.is_empty() {
            let left = directory.left(&away).await.map_err(storage)?;
            asker.left.extend(left);
        }
        Ok(asker)
    }

    async fn view(&self, me: &Dot, id: &CalendarId) -> Result<CalendarView, Fault> {
        let owners = self.folded().owners(std::slice::from_ref(id));
        let asker = self.asker(me, owners).await?;
        self.folded().view(&asker, id)
    }

    /// An event, if `me` sees all of it: on the calendar it was made on, or
    /// on that of someone who is invited.
    async fn event(
        &self,
        me: &Dot,
        id: &CalendarId,
        event: &Id,
        on: Option<Date>,
    ) -> Result<EventView, Fault> {
        let others = {
            let folded = self.folded();
            let calendar = folded.known(id).ok_or_else(no_event)?;
            let kept = calendar.event_named(event).ok_or_else(no_event)?;
            let mut others = BTreeSet::from([calendar.owner().clone()]);
            others.extend(kept.dots().cloned());
            others
        };
        let asker = self.asker(me, others).await?;
        self.folded().event(&asker, id, event, on)
    }
}

impl Asker<'_> {
    fn level(&self, calendar: &Calendar) -> Option<Level> {
        calendar.level(self.me, self.reached.contains(calendar.owner()))
    }

    /// Whether they may see what the event is, for all that anyone wrote in
    /// it. On their own calendar, and of what they are invited to or took
    /// over, that is so also for one who is gone: nobody they were kept from
    /// could write it.
    fn sees(&self, calendar: &Calendar, kept: &Kept) -> bool {
        let theirs = calendar.organiser(kept) == self.me || kept.event.guests.contains(self.me);
        let mut hands = kept.hands.iter();
        hands.all(|dot| self.known.contains(dot) || theirs && self.lost.contains(dot))
    }

    /// Whether there is anyone for them who organises it, or who did and is
    /// gone while it stands.
    fn stands(&self, calendar: &Calendar, kept: &Kept) -> bool {
        let organiser = calendar.organiser(kept);
        self.reached.contains(organiser) || self.left.contains(organiser)
    }

    /// Whether they may change it as it is.
    fn changes(&self, calendar: &Calendar, kept: &Kept) -> bool {
        let may = match &kept.taken {
            Some(taken) => taken == self.me,
            None => self.level(calendar) >= Some(Level::Write),
        };
        may && self.may_change(kept)
    }

    /// Those invited whom they may be told of.
    fn guests<'k>(&self, kept: &'k Kept) -> impl Iterator<Item = &'k Dot> {
        let guests = kept.event.guests.iter();
        guests.filter(|dot| self.known.contains(*dot))
    }

    /// Whether they may be with all who are invited, and so change it.
    fn may_change(&self, kept: &Kept) -> bool {
        let mut guests = kept.event.guests.iter();
        guests.all(|dot| self.known.contains(dot) || self.lost.contains(dot))
    }
}

impl Folded {
    /// The calendar, whoever asks. A dot's own is there before its log is.
    fn known(&self, id: &CalendarId) -> Option<Cow<'_, Calendar>> {
        match self.calendars.get(id) {
            Some(calendar) => Some(Cow::Borrowed(calendar)),
            // Its first entry does not read: nobody knows whose it is.
            None if self.broken.contains_key(id) => None,
            None => Some(Cow::Owned(Calendar::own(id.owned()?))),
        }
    }

    fn level(&self, asker: &Asker, id: &CalendarId) -> Option<Level> {
        asker.level(&*self.known(id)?)
    }

    /// The calendar and what the asker may do with it, if they see anything
    /// of it.
    fn calendar(
        &self,
        asker: &Asker,
        id: &CalendarId,
    ) -> Result<(Cow<'_, Calendar>, Level), Fault> {
        let calendar = self.known(id).ok_or_else(unknown)?;
        let level = asker.level(&calendar).ok_or_else(unknown)?;
        match self.broken.get(id) {
            Some(fault) => Err(fault.clone()),
            None => Ok((calendar, level)),
        }
    }

    /// Whether it has begun. One whose first entry does not read has, and
    /// nobody can be told more of it.
    fn begun(&self, id: &CalendarId) -> Result<bool, Fault> {
        match (self.calendars.contains_key(id), self.broken.get(id)) {
            (false, Some(fault)) => Err(fault.clone()),
            (begun, _) => Ok(begun),
        }
    }

    /// `me`'s own calendar, those they made, those shared with them and those
    /// for everyone, but for the ones set aside.
    fn mine(&self, me: &Dot) -> Vec<CalendarId> {
        let mut others: BTreeSet<&CalendarId> = self.of.get(me).into_iter().flatten().collect();
        others.extend(&self.open);
        let own = CalendarId::own(me);
        others.remove(&own);
        let all = std::iter::once(own).chain(others.into_iter().cloned());
        all.filter(|id| !self.broken.contains_key(id)).collect()
    }

    /// How many calendars `me` made and did not delete.
    fn made(&self, me: &Dot) -> usize {
        let of = self.of.get(me).into_iter().flatten();
        let made = of.filter_map(|id| self.calendars.get(id));
        made.filter(|c| c.name().is_some() && c.owner() == me)
            .count()
    }

    /// Those whom what is told of the calendars themselves is about: whose
    /// they are, who named them and with whom they are shared.
    fn owners(&self, ids: &[CalendarId]) -> BTreeSet<Dot> {
        let mut owners = BTreeSet::new();
        for calendar in ids.iter().filter_map(|id| self.known(id)) {
            owners.extend([calendar.owner().clone(), calendar.named().clone()]);
            owners.extend(calendar.shared().keys().cloned());
        }
        owners
    }

    /// Those whom what is on the calendars is about, or was written by, with
    /// whose calendars it was made on.
    fn others(&self, ids: &[CalendarId]) -> BTreeSet<Dot> {
        let mut others: BTreeSet<&Dot> = BTreeSet::new();
        for id in ids {
            if let Some(calendar) = self.calendars.get(id) {
                others.insert(calendar.owner());
                others.extend(calendar.events().flat_map(Kept::dots));
            }
        }
        let own: Vec<Dot> = ids.iter().filter_map(CalendarId::owned).collect();
        for dot in &own {
            for (_, calendar, kept) in self.invitations(dot) {
                others.insert(calendar.owner());
                others.extend(kept.dots());
            }
        }
        let mut others: BTreeSet<Dot> = others.into_iter().cloned().collect();
        others.extend(own);
        others
    }

    /// What someone who takes over from `from` gets, by calendar, but for
    /// what is on one that is set aside. `from`'s own may be there with
    /// nothing that others are invited to.
    fn held(&self, from: &Dot, on: Date) -> Vec<Theirs> {
        let mut ids: BTreeSet<&CalendarId> = self.of.get(from).into_iter().flatten().collect();
        ids.extend(
            self.invited
                .get(from)
                .into_iter()
                .flatten()
                .map(|(id, _)| id),
        );
        let own = CalendarId::own(from);
        ids.insert(&own);
        ids.retain(|id| !self.broken.contains_key(id));
        let there = ids.into_iter().filter_map(|id| {
            let calendar = self.calendars.get(id)?;
            let mut theirs = Theirs {
                id: id.clone(),
                from: from.clone(),
                held: Held::default(),
                dots: BTreeSet::new(),
                managers: Vec::new(),
            };
            let Held {
                events,
                private,
                calendars,
            } = &mut theirs.held;
            let dots = &mut theirs.dots;
            if calendar.name().is_some() {
                // Shared with them, or theirs.
                if calendar.owner() != from {
                    return None;
                }
                *calendars = 1;
                dots.extend(calendar.events().flat_map(Kept::dots).cloned());
                dots.extend(calendar.shared().keys().cloned());
                let shared = calendar.shared().iter();
                let managers = shared.filter(|(_, level)| **level == Level::Manage);
                theirs.managers = managers.map(|(dot, _)| dot.clone()).collect();
                return Some(theirs);
            }
            for kept in calendar.held(from, on) {
                *events += 1;
                *private += usize::from(kept.event.what.private);
                dots.extend(kept.dots().cloned());
            }
            let ahead = calendar.ahead(from, on).next().is_some();
            ahead.then_some(theirs)
        });
        there.collect()
    }

    /// The events on `me`'s calendars and those they are invited to, whether or
    /// not they see what each is, of which `holds` holds: the date it begins,
    /// where it is, and on which of its times alone if not on all. The last
    /// come first.
    fn holding(
        &self,
        me: &Dot,
        holds: impl Fn(&What) -> bool,
    ) -> Vec<(Date, CalendarId, Id, Option<Date>)> {
        let mut there = BTreeSet::new();
        let mut look = |id: &CalendarId, kept: &Kept| {
            if holds(&kept.event.what) {
                let first = kept.event.what.when.first();
                there.insert((first, id.clone(), kept.id.clone(), None));
                return;
            }
            let mut once = kept.once.iter();
            let found = once.find_map(|(on, once)| {
                let what = once.what.as_ref()?;
                holds(what).then(|| (what.when.first(), *on))
            });
            if let Some((first, on)) = found {
                there.insert((first, id.clone(), kept.id.clone(), Some(on)));
            }
        };
        for id in self.mine(me) {
            if let Some(calendar) = self.calendars.get(&id) {
                calendar.events().for_each(|kept| look(&id, kept));
            }
        }
        for (id, _, kept) in self.invitations(me) {
            look(id, kept);
        }
        there.into_iter().rev().collect()
    }

    /// What `dot` is invited to or took over, with the calendar it is on.
    fn invitations(&self, dot: &Dot) -> impl Iterator<Item = (&CalendarId, &Calendar, &Kept)> {
        let invited = self.invited.get(dot).into_iter().flatten();
        invited.filter_map(|(id, event)| {
            let calendar = self.calendars.get(id)?;
            Some((id, calendar, calendar.event_named(event)?))
        })
    }

    fn view(&self, asker: &Asker, id: &CalendarId) -> Result<CalendarView, Fault> {
        let (calendar, level) = self.calendar(asker, id)?;
        let shared = (level == Level::Manage).then(|| Sharing {
            everyone: calendar.everyone(),
            dots: {
                let shared = calendar.shared().iter();
                let shared = shared.filter(|(dot, _)| asker.known.contains(*dot));
                let one = |(dot, level): (&Dot, &Level)| Shared {
                    dot: dot.clone(),
                    level: *level,
                };
                shared.map(one).collect()
            },
        });
        Ok(CalendarView {
            id: id.clone(),
            name: match asker.known.contains(calendar.named()) {
                true => calendar.name(),
                false => calendar.owners_name(),
            }
            .map(str::to_owned),
            owner: calendar.owner().clone(),
            level,
            shared,
        })
    }

    /// The times on one calendar that the asker sees anything of.
    fn on<'a>(&'a self, asker: &Asker, on: &'a CalendarId, days: &Days) -> Vec<Found<'a>> {
        let mut found = Vec::new();
        let Ok((calendar, level)) = self.calendar(asker, on) else {
            return found;
        };
        let owner = calendar.owner();
        let own = on.owned().is_some();
        // On a dot's own calendar, what is kept from the asker still keeps
        // the dot busy, as `busy` says to anyone.
        let hidden = |what: &What| (own && !what.free).then_some(Sight::Busy);
        if let Some(calendar) = self.calendars.get(on) {
            let reached = asker.reached.contains(owner);
            for time in calendar.events().flat_map(|kept| kept.times(days)) {
                let sight = match asker.sees(calendar, time.event) {
                    true => calendar.sight(asker.me, reached, time.event, time.what),
                    false => hidden(time.what),
                };
                if let Some(sight) = sight {
                    let home = on;
                    found.push(Found {
                        on,
                        home,
                        time,
                        sight,
                    });
                }
            }
        }
        if own {
            for (home, calendar, kept) in self.invitations(owner) {
                let mine = owner == asker.me;
                let stands = asker.stands(calendar, kept);
                // The calendar of someone who is gone is there for nobody.
                if !stands && (mine || asker.known.contains(calendar.organiser(kept))) {
                    continue;
                }
                let sees = stands && asker.sees(calendar, kept);
                for time in kept.times(days) {
                    let sight = match (sees, mine) {
                        (true, true) => Some(Sight::All),
                        (true, false) => level.sight(time.what),
                        (false, true) => None,
                        (false, false) => hidden(time.what),
                    };
                    // What they do not come to does not keep them busy.
                    let no = kept.answer(owner, Some(time.span.on)) == Some(Reply::No);
                    if let Some(sight) = sight
                        && !(no && sight == Sight::Busy)
                    {
                        found.push(Found {
                            on,
                            home,
                            time,
                            sight,
                        });
                    }
                }
            }
        }
        found
    }

    fn time(&self, asker: &Asker, one: &Found) -> TimeView {
        let calendar = &self.calendars[one.home];
        let Time {
            event: kept,
            what,
            span,
        } = &one.time;
        let what = (one.sight == Sight::All).then(|| Brief {
            calendar: one.home.clone(),
            event: kept.id.clone(),
            date: span.on,
            when: span.when.clone(),
            title: what.title.clone(),
            place: what.place.clone(),
            private: what.private,
            free: what.free,
            remind: what.remind.clone(),
            repeats: kept.event.repeat.is_some(),
            guests: asker.guests(kept).count() as u32,
            invited: kept.event.guests.contains(asker.me),
            answer: kept.answer(asker.me, Some(span.on)),
            organiser: calendar.organiser(kept).clone(),
            left: asker.left.contains(calendar.organiser(kept)),
            change: asker.changes(calendar, kept),
        });
        TimeView {
            on: one.on.clone(),
            start: span.start.as_millisecond(),
            end: span.end.as_millisecond(),
            days: match span.when {
                When::Days { first, last } => Some((first, last)),
                When::Timed { .. } => None,
            },
            guess: span.guess,
            what,
        }
    }

    /// When `dot` is busy, with what is on its own calendar and what it is
    /// invited to.
    fn busy(&self, dot: &Dot, own: &CalendarId, days: &Days) -> Vec<BusyTime> {
        let mut all: BTreeMap<bool, Vec<(i64, i64)>> = BTreeMap::new();
        let mut add = |sure: bool, time: Time| {
            if !time.what.free {
                let span = &time.span;
                let (start, end) = (span.start.as_millisecond(), span.end.as_millisecond());
                all.entry(sure).or_default().push((start, end));
            }
        };
        let own = self
            .calendars
            .get(own)
            .into_iter()
            .flat_map(Calendar::events);
        for time in own.flat_map(|kept| kept.times(days)) {
            add(true, time);
        }
        for (_, _, kept) in self.invitations(dot) {
            let theirs = kept.taken.as_ref() == Some(dot);
            for time in kept.times(days) {
                match kept.answer(dot, Some(time.span.on)) {
                    _ if theirs => add(true, time),
                    Some(Reply::No) => {}
                    answer => add(answer == Some(Reply::Yes), time),
                }
            }
        }
        let mut busy: Vec<BusyTime> = Vec::new();
        for (sure, mut times) in all {
            times.sort_unstable();
            let first = busy.len();
            for (start, end) in times {
                match busy[first..].last_mut() {
                    Some(last) if start <= last.end => last.end = last.end.max(end),
                    _ => busy.push(BusyTime { start, end, sure }),
                }
            }
        }
        busy.sort_by_key(|time| (time.start, time.end, !time.sure));
        busy
    }

    fn event(
        &self,
        asker: &Asker,
        id: &CalendarId,
        event: &Id,
        on: Option<Date>,
    ) -> Result<EventView, Fault> {
        let calendar = self.calendars.get(id).ok_or_else(no_event)?;
        let kept = calendar.event_named(event).ok_or_else(no_event)?;
        let one = match on {
            None => None,
            Some(date) => {
                let what = kept.at(date).ok_or_else(no_event)?;
                Some(OneView { date, what })
            }
        };
        let what = one.as_ref().map_or(&kept.event.what, |one| &one.what);
        if !asker.stands(calendar, kept) || !asker.sees(calendar, kept) {
            return Err(no_event());
        }
        let reached = asker.reached.contains(calendar.organiser(kept));
        let invited = kept.event.guests.contains(asker.me).then_some(Sight::All);
        let here = invited.max(calendar.sight(asker.me, reached, kept, what));
        let guests = kept.event.guests.iter().chain(&kept.taken);
        let theirs = guests.filter_map(|dot| {
            self.level(asker, &CalendarId::own(dot))
                .filter(|_| dot != asker.me)?
                .sight(what)
        });
        if theirs.chain(here).max() != Some(Sight::All) {
            return Err(no_event());
        }
        if let Some(fault) = self.broken.get(id) {
            return Err(fault.clone());
        }
        let mut event = kept.event.clone();
        event.guests = asker.guests(kept).cloned().collect();
        let guests = event.guests.iter().map(|dot| Guest {
            dot: dot.clone(),
            answer: kept.answer(dot, on),
        });
        let guests = guests.collect();
        Ok(EventView {
            calendar: id.clone(),
            id: kept.id.clone(),
            version: kept.version.clone(),
            by: kept.by.clone(),
            at: kept.at,
            event,
            on: one,
            apart: kept.once.keys().copied().collect(),
            guests,
            organiser: calendar.organiser(kept).clone(),
            left: asker.left.contains(calendar.organiser(kept)),
            change: asker.changes(calendar, kept),
        })
    }

    /// Folds one entry of a calendar's log, and what it means for those it
    /// is about.
    fn entry(
        &mut self,
        change: u64,
        id: &CalendarId,
        number: u64,
        entry: &Entry,
    ) -> Result<(), Fault> {
        let before = self
            .calendars
            .get(id)
            .map(|c| c.about(&entry.id, &entry.fact));
        let before = before.unwrap_or_default();
        match self.calendars.get_mut(id) {
            None => {
                let begun = Calendar::begin(number, entry)?;
                self.calendars.insert(id.clone(), begun);
            }
            // Left out if it is refused, and noted as that.
            Some(calendar) => {
                if calendar.apply(number, entry).is_err() {
                    return Ok(());
                }
            }
        }
        let calendar = &self.calendars[id];
        let after = calendar.about(&entry.id, &entry.fact);
        self.changed.insert(id.clone(), change);
        for one in before.invited.union(&after.invited) {
            let (event, dot) = one;
            let of = self.invited.entry(dot.clone()).or_default();
            let place = (id.clone(), event.clone());
            if after.invited.contains(one) {
                of.insert(place);
            } else {
                of.remove(&place);
            }
            self.changed.insert(CalendarId::own(dot), change);
        }
        if entry.fact.is_of_events() {
            return Ok(());
        }
        let own = calendar.name().is_none();
        for dot in before.has.union(&after.has) {
            let of = self.of.entry(dot.clone()).or_default();
            if after.has.contains(dot) {
                of.insert(id.clone());
            } else {
                of.remove(id);
            }
            self.listed.insert(dot.clone(), change);
        }
        // A dot's own is not on everyone's list, however much they may see.
        let open = !own && after.open;
        if open {
            self.open.insert(id.clone());
        }
        if open || self.open.contains(id) {
            self.listed_to_all = change;
        }
        if !open {
            self.open.remove(id);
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
        Some(self.calendars.get(&id).map_or(0, Calendar::newest))
    }

    fn rows(&mut self, change: &Moved, rows: &[Row]) {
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

/// Which calendar's log one is, by its name.
fn whose(log: &str) -> Option<CalendarId> {
    log.strip_prefix(CALENDAR)?.parse().ok()
}

fn log_of(id: &CalendarId) -> String {
    format!("{CALENDAR}{id}")
}

fn place(cursor: &Cursor) -> Result<u64, Fault> {
    cursor.0.parse().map_err(|_| not_ours(&cursor.0))
}

fn not_ours(cursor: &str) -> Fault {
    let detail = format!("{cursor:?} is not a cursor from here");
    Fault::new(Code::BadRequest, detail)
}

fn few(what: &str, many: usize, most: usize) -> Result<(), Fault> {
    if many > most {
        let detail = format!("{many} {what}: at most {most}");
        return Err(Fault::new(Code::BadRequest, detail));
    }
    Ok(())
}

/// Whether `view` still goes into an answer with `room` left, which it then
/// takes. The first always does, or an answer could be empty and never end.
fn fits(room: &mut usize, view: &impl Serialize, first: bool) -> bool {
    let bytes = serde_json::to_vec(view).expect("a view serializes").len();
    let fits = first || bytes <= *room;
    *room = room.saturating_sub(bytes);
    fits
}

/// What someone is told who sees nothing of a calendar, there or not.
fn unknown() -> Fault {
    Fault::new(Code::NotFound, "no such calendar")
}

fn no_event() -> Fault {
    Fault::new(Code::NotFound, "no such event")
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
