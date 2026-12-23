//! When things are, and how they repeat.
//!
//! **A time is kept as it was meant**: the date and the time of day in the
//! place it was set for, with the place's time zone, and never the instant
//! it comes to. "Mondays at nine in Shanghai" stays at nine there whatever
//! any other place's clocks do, and still does after a country changes its
//! rules. The instant is worked out when someone asks.
//!
//! **Whole days have no zone.** A birthday is on its date wherever one is.
//!
//! **Repeating** is a part of RFC 5545's rules, the part that people can say
//! in a sentence. As there, a date that a month or a year does not have is
//! passed over, and is not made another: the 31st is not in April.

use std::fmt;

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::{TimeZone, TimeZoneDatabase};
use jiff::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

/// The longest an event may be, in days.
pub const MAX_DAYS: i32 = 366;

/// The last year there is. Dates end with 9999, and what is on one goes on
/// past it, elsewhere or for long.
pub const LAST_YEAR: i16 = 9000;

/// The most times an event may be said to repeat, and the most periods
/// between two times.
pub const MAX_COUNT: u32 = 1000;
pub const MAX_INTERVAL: u32 = 100;

/// Why something is no time, or no way to repeat. For people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad(pub String);

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Bad {}

fn bad<T>(why: impl Into<String>) -> Result<T, Bad> {
    Err(Bad(why.into()))
}

/// When an event is, or the first of its times if it repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum When {
    /// From one time of day to another, both as the clocks in `zone` show
    /// them.
    Timed {
        start: DateTime,
        end: DateTime,
        /// By its IANA name: `Asia/Shanghai`.
        zone: String,
    },
    /// Whole days, from the first to the last, which may be the same.
    Days { first: Date, last: Date },
}

/// How an event repeats after its first time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repeat {
    pub every: Every,
    /// Every so many of them: 2 with `week` is every other week.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub interval: u32,
    /// How long it goes on; for ever if not said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Until>,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Every {
    Day {},
    /// On these days of the week, Monday the first of a week. The first
    /// time's day is one of them.
    Week {
        on: Vec<DayOfWeek>,
    },
    Month {
        on: MonthOn,
    },
    /// On the first time's date.
    Year {},
}

/// Which day of a month. The first time's is that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonthOn {
    /// The first time's day of the month.
    Date,
    /// The last day of the month, whichever that is.
    LastDay,
    /// The first time's day of the week, as many weeks into the month as it
    /// is: the second Tuesday.
    Weekday,
    /// The last of the first time's day of the week in the month.
    LastWeekday,
}

/// How long it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Until {
    /// So many times, the first included.
    Count { times: u32 },
    /// Up to this date and on it, as dates are where the event is.
    Date { last: Date },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayOfWeek {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl From<Weekday> for DayOfWeek {
    fn from(day: Weekday) -> DayOfWeek {
        match day {
            Weekday::Monday => DayOfWeek::Mon,
            Weekday::Tuesday => DayOfWeek::Tue,
            Weekday::Wednesday => DayOfWeek::Wed,
            Weekday::Thursday => DayOfWeek::Thu,
            Weekday::Friday => DayOfWeek::Fri,
            Weekday::Saturday => DayOfWeek::Sat,
            Weekday::Sunday => DayOfWeek::Sun,
        }
    }
}

/// What each time zone's clocks do, and when. Countries change it, a few
/// times a year.
#[derive(Debug, Clone)]
pub struct Zones(TimeZoneDatabase);

impl Default for Zones {
    /// Those built into the program, as new as its build.
    fn default() -> Zones {
        Zones(TimeZoneDatabase::bundled())
    }
}

impl Zones {
    pub fn new(zones: TimeZoneDatabase) -> Zones {
        Zones(zones)
    }

    fn get(&self, zone: &str) -> Option<TimeZone> {
        self.0.get(zone).ok()
    }

    /// Refuses a zone that is not among them. To be asked before something
    /// is written, and never of what is: a newer program may have known it.
    pub fn check(&self, zone: &str) -> Result<(), Bad> {
        match self.get(zone) {
            Some(_) => Ok(()),
            None => bad(format!("{zone:?} is not a time zone")),
        }
    }
}

/// Some days of someone's: those they look at.
#[derive(Debug, Clone)]
pub struct Days {
    zones: Zones,
    zone: String,
    first: Date,
    last: Date,
    start: Timestamp,
    end: Timestamp,
}

impl Days {
    /// From `first` to `last`, both included, as days are in `zone`.
    pub fn new(zones: &Zones, first: Date, last: Date, zone: &str) -> Result<Days, Bad> {
        zones.check(zone)?;
        if last < first {
            return bad(format!("{last} is before {first}"));
        }
        let after = near(last)?.saturating_add(1.day());
        let start = |day: Date| {
            instant(zones, zone, day.into()).ok_or_else(|| Bad(format!("{day} is too far off")))
        };
        Ok(Days {
            zones: zones.clone(),
            zone: zone.to_owned(),
            first,
            last,
            start: start(first)?,
            end: start(after)?,
        })
    }
}

/// When a zone's clocks show `time`. If they skip it as they are put forward,
/// it is as much later; if they show it twice, it is the first.
fn instant(zones: &Zones, zone: &str, time: DateTime) -> Option<Timestamp> {
    let at = time.to_zoned_datetime(zones.get(zone)?).ok()?;
    Some(at.timestamp())
}

/// One time of an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The date it was to begin on, where the event is. No two times of an
    /// event have the same, so it names this one, and still does when this
    /// one is moved.
    pub on: Date,
    pub when: When,
    /// When it begins and ends, a whole day being from midnight to midnight
    /// where whoever looks is.
    pub start: Timestamp,
    pub end: Timestamp,
    /// Its time zone is not one this program knows, and was taken for that of
    /// whoever looks.
    pub guess: bool,
}

fn near(date: Date) -> Result<Date, Bad> {
    if date.year() > LAST_YEAR {
        return bad(format!("{date} is after the year {LAST_YEAR}"));
    }
    Ok(date)
}

impl When {
    /// The date it begins on, where it is.
    pub fn first(&self) -> Date {
        match self {
            When::Timed { start, .. } => start.date(),
            When::Days { first, .. } => *first,
        }
    }

    /// What must hold whatever the zones' rules are: [`Zones::check`] says
    /// whether its zone is one.
    pub fn check(&self) -> Result<(), Bad> {
        near(self.first())?;
        let long = |first: Date, last: Date| {
            let days = first.until(last).map(|span| span.get_days());
            days.map_or(true, |days| days >= MAX_DAYS)
        };
        match self {
            When::Timed { start, end, zone } => {
                if zone.is_empty() || zone.len() > 64 || zone.chars().any(char::is_control) {
                    return bad(format!("{zone:?} is not a time zone"));
                }
                if start.second() != 0 || start.subsec_nanosecond() != 0 {
                    return bad("it begins on a minute");
                }
                if end.second() != 0 || end.subsec_nanosecond() != 0 {
                    return bad("it ends on a minute");
                }
                if long(start.date(), end.date()) {
                    return bad(format!("it is longer than {MAX_DAYS} days"));
                }
                if end <= start {
                    return bad("it ends before it begins, or as it does");
                }
            }
            When::Days { first, last } => {
                if last < first {
                    return bad(format!(
                        "its last day, {last}, is before its first, {first}"
                    ));
                }
                if long(*first, *last) {
                    return bad(format!("it is longer than {MAX_DAYS} days"));
                }
            }
        }
        Ok(())
    }

    /// When it begins and ends for whoever looks at `days`: see [`Span`]. If
    /// it would end before it begins, since the time it begins at is skipped,
    /// it is as long as the clocks said it was.
    fn instants(&self, days: &Days) -> Option<(Timestamp, Timestamp, bool)> {
        let (start, end, zone) = match self {
            When::Timed { start, end, zone } => (*start, *end, zone),
            When::Days { first, last } => {
                let after = last.saturating_add(1.day());
                ((*first).into(), after.into(), &days.zone)
            }
        };
        let guess = days.zones.get(zone).is_none();
        let zone = if guess { &days.zone } else { zone };
        let at = |time| instant(&days.zones, zone, time);
        let (from, to) = (at(start)?, at(end)?);
        if to > from {
            return Some((from, to, guess));
        }
        let to = from.checked_add(start.duration_until(end)).ok()?;
        Some((from, to, guess))
    }

    /// The same on another date; none past the end of all dates.
    pub(crate) fn on(&self, date: Date) -> Option<When> {
        let days = self.first().until(date).ok()?;
        Some(match self {
            When::Timed { start, end, zone } => When::Timed {
                start: start.checked_add(days).ok()?,
                end: end.checked_add(days).ok()?,
                zone: zone.clone(),
            },
            When::Days { first, last } => When::Days {
                first: first.checked_add(days).ok()?,
                last: last.checked_add(days).ok()?,
            },
        })
    }

    /// This as the time of an event that was to begin on `on`, if some of it
    /// is on those days.
    pub(crate) fn span(self, on: Date, days: &Days) -> Option<Span> {
        let (first, last) = match &self {
            When::Timed { start, end, .. } => {
                // No two zones are further apart, and most are not near.
                let apart = 2.days();
                (
                    start.date().saturating_sub(apart),
                    end.date().saturating_add(apart),
                )
            }
            When::Days { first, last } => (*first, *last),
        };
        if first > days.last || last < days.first {
            return None;
        }
        let (start, end, guess) = self.instants(days)?;
        let whole = matches!(self, When::Days { .. });
        (whole || start < days.end && end > days.start).then_some(Span {
            on,
            when: self,
            start,
            end,
            guess,
        })
    }

    /// Its times, or its only one, that are on those days, the first of them
    /// first.
    pub fn times(&self, repeat: Option<&Repeat>, days: &Days) -> Vec<Span> {
        let Some(repeat) = repeat else {
            return self.clone().span(self.first(), days).into_iter().collect();
        };
        // From long enough before them that it may still go on, or that a
        // zone's date is behind; to as long after.
        let length = match self {
            When::Timed { start, end, .. } => start.date().until(end.date()),
            When::Days { first, last } => first.until(*last),
        };
        let length = length.map_or(0, |span| span.get_days()) + 2;
        let from = days.first.saturating_sub(length.days());
        let to = days.last.saturating_add(2.days());
        repeat
            .dates(self.first(), from)
            .take_while(|date| *date <= to)
            .filter_map(|date| self.on(date)?.span(date, days))
            .collect()
    }

    /// The dates of its times that end on `day` or later, where it is.
    pub(crate) fn ending_from<'a>(
        &'a self,
        repeat: Option<&'a Repeat>,
        day: Date,
    ) -> Box<dyn Iterator<Item = Date> + 'a> {
        let length = match self {
            When::Timed { start, end, .. } => start.date().until(end.date()),
            When::Days { first, last } => first.until(*last),
        };
        let from = day.saturating_sub(length.map_or(0, |span| span.get_days()).days());
        let first = self.first();
        match repeat {
            None => Box::new(Some(first).into_iter().filter(move |date| *date >= from)),
            Some(repeat) => Box::new(repeat.dates(first, from)),
        }
    }

    /// Whether the event has a time that was to begin on `date`.
    pub fn has(&self, repeat: Option<&Repeat>, date: Date) -> bool {
        let first = self.first();
        match repeat {
            None => date == first,
            Some(repeat) => repeat.dates(first, date).next() == Some(date),
        }
    }
}

impl Repeat {
    /// Refuses what does not go with an event that is first on `first`.
    pub fn check(&self, first: Date) -> Result<(), Bad> {
        if self.interval == 0 || self.interval > MAX_INTERVAL {
            return bad(format!(
                "every {} of them: 1 to {MAX_INTERVAL}",
                self.interval
            ));
        }
        match self.until {
            Some(Until::Count { times }) if times == 0 || times > MAX_COUNT => {
                return bad(format!("{times} times: 1 to {MAX_COUNT}"));
            }
            Some(Until::Date { last }) if last < first => {
                return bad(format!("it ends on {last}, before its first time"));
            }
            _ => {}
        }
        match &self.every {
            Every::Week { on } => {
                let mut each = on.clone();
                each.sort();
                each.dedup();
                if each.len() != on.len() {
                    return bad("a day of the week is there twice");
                }
                if !on.contains(&first.weekday().into()) {
                    return bad("its first time is not on one of its days of the week");
                }
            }
            Every::Month {
                on: MonthOn::LastDay,
            } if first != first.last_of_month() => {
                return bad("its first time is not on the last day of a month");
            }
            Every::Month {
                on: MonthOn::LastWeekday,
            } if first.saturating_add(7.days()).month() == first.month() => {
                return bad("its first time is not the last of that day in its month");
            }
            _ => {}
        }
        Ok(())
    }

    /// The dates of an event that is first on `first`, those before `from`
    /// left out.
    fn dates(&self, first: Date, from: Date) -> impl Iterator<Item = Date> + '_ {
        let interval = i64::from(self.interval.max(1));
        // Whole periods passed over at once; not if they must be counted,
        // and then there are not many.
        let skipped = match self.until {
            Some(Until::Count { .. }) => 0,
            _ => (self.periods(first, from) / interval - 1).max(0),
        };
        let left = match self.until {
            Some(Until::Count { times }) => times as usize,
            _ => usize::MAX,
        };
        let last = match self.until {
            Some(Until::Date { last }) => last,
            _ => Date::MAX,
        };
        (skipped..)
            .map(move |n| self.period(first, n.checked_mul(interval)?))
            // Past the end of all dates there is nothing.
            .take_while(Option::is_some)
            .flatten()
            .flatten()
            .filter(move |date| *date >= first)
            .take(left)
            .take_while(move |date| *date <= last)
            .filter(move |date| *date >= from)
    }

    /// How many periods, whole or begun, `to` is after `first`, or a few
    /// less.
    fn periods(&self, first: Date, to: Date) -> i64 {
        let months = |a: Date| i64::from(a.year()) * 12 + i64::from(a.month());
        match self.every {
            Every::Day {} | Every::Week { .. } => {
                let days = first.until(to).map_or(0, |span| i64::from(span.get_days()));
                match self.every {
                    Every::Day {} => days,
                    _ => days / 7,
                }
            }
            Every::Month { .. } => months(to) - months(first),
            Every::Year {} => i64::from(to.year()) - i64::from(first.year()),
        }
    }

    /// The dates in the `n`th period after that of `first`, in their order;
    /// none past the end of all dates.
    fn period(&self, first: Date, n: i64) -> Option<Vec<Date>> {
        let month = || {
            let n = i32::try_from(n).ok()?;
            first.first_of_month().checked_add(n.months()).ok()
        };
        Some(match &self.every {
            Every::Day {} => vec![first.checked_add(i32::try_from(n).ok()?.days()).ok()?],
            Every::Week { on } => {
                let back = i32::from(first.weekday().to_monday_zero_offset());
                let monday = first.checked_sub(back.days()).ok()?;
                let monday = monday.checked_add(i32::try_from(n).ok()?.weeks()).ok()?;
                let mut on = on.clone();
                on.sort();
                let dates = on
                    .iter()
                    .map(|day| monday.checked_add((*day as i32).days()).ok());
                dates.collect::<Option<_>>()?
            }
            Every::Month { on } => {
                let month = month()?;
                let nth = |nth| month.nth_weekday_of_month(nth, first.weekday()).ok();
                let date = match on {
                    MonthOn::Date => Date::new(month.year(), month.month(), first.day()).ok(),
                    MonthOn::LastDay => Some(month.last_of_month()),
                    MonthOn::Weekday => nth((first.day() - 1) / 7 + 1),
                    MonthOn::LastWeekday => nth(-1),
                };
                date.into_iter().collect()
            }
            Every::Year {} => {
                let year = i16::try_from(i64::from(first.year()) + n).ok()?;
                // No 29 February in this year is no end of them.
                Date::new(year, 1, 1).ok()?;
                Date::new(year, first.month(), first.day())
                    .ok()
                    .into_iter()
                    .collect()
            }
        })
    }
}
