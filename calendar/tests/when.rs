//! When things are: each way to repeat against its meaning, day by day, and
//! what clocks do.

use jiff::ToSpan;
use jiff::civil::{Date, date};
use kuri_dot_calendar::when::{DayOfWeek, LAST_YEAR, MAX_COUNT};
use kuri_dot_calendar::{Days, Every, MonthOn, Repeat, Span, Until, When, Zones};

fn timed(start: &str, end: &str, zone: &str) -> When {
    When::Timed {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
        zone: zone.into(),
    }
}

fn zones() -> Zones {
    Zones::default()
}

fn day(on: Date) -> When {
    When::Days {
        first: on,
        last: on,
    }
}

fn every(every: Every) -> Repeat {
    Repeat {
        every,
        interval: 1,
        until: None,
    }
}

fn on(spans: &[Span]) -> Vec<String> {
    spans.iter().map(|s| s.on.to_string()).collect()
}

fn utc(span: &Span) -> (String, String) {
    (span.start.to_string(), span.end.to_string())
}

/// Whether an event first on `first` is on `day`, as one would say it.
fn meant(r: &Repeat, first: Date, day: Date) -> bool {
    let interval = r.interval as i32;
    let apart = |a: Date, b: Date| a.until(b).unwrap().get_days();
    let monday = |d: Date| {
        let back = i32::from(d.weekday().to_monday_zero_offset());
        d.checked_sub(back.days()).unwrap()
    };
    let months = |d: Date| i32::from(d.year()) * 12 + i32::from(d.month());
    if day < first {
        return false;
    }
    match &r.every {
        Every::Day {} => apart(first, day) % interval == 0,
        Every::Week { on } => {
            on.contains(&day.weekday().into())
                && apart(monday(first), monday(day)) / 7 % interval == 0
        }
        Every::Month { on } => {
            (months(day) - months(first)) % interval == 0
                && match on {
                    MonthOn::Date => day.day() == first.day(),
                    MonthOn::LastDay => day.tomorrow().unwrap().day() == 1,
                    MonthOn::Weekday => {
                        day.weekday() == first.weekday()
                            && (day.day() - 1) / 7 == (first.day() - 1) / 7
                    }
                    MonthOn::LastWeekday => {
                        day.weekday() == first.weekday()
                            && day.checked_add(7.days()).unwrap().month() != day.month()
                    }
                }
        }
        Every::Year {} => {
            (i32::from(day.year()) - i32::from(first.year())) % interval == 0
                && (day.month(), day.day()) == (first.month(), first.day())
        }
    }
}

#[test]
fn each_way_to_repeat_is_what_it_says() {
    let mut tried = [0; 8];
    // Two years with a 29 February in the second.
    for n in (0..730).step_by(5) {
        let first = date(2027, 3, 1).checked_add(n.days()).unwrap();
        let own = DayOfWeek::from(first.weekday());
        let mut week = vec![own];
        for more in [DayOfWeek::Sun, DayOfWeek::Mon, DayOfWeek::Thu] {
            if more != own {
                week.push(more);
            }
        }
        let ways = [
            Every::Day {},
            Every::Week { on: vec![own] },
            Every::Week { on: week },
            Every::Month { on: MonthOn::Date },
            Every::Month {
                on: MonthOn::LastDay,
            },
            Every::Month {
                on: MonthOn::Weekday,
            },
            Every::Month {
                on: MonthOn::LastWeekday,
            },
            Every::Year {},
        ];
        for (way, every) in ways.into_iter().enumerate() {
            for interval in [1, 2, 5] {
                let mut r = Repeat {
                    every: every.clone(),
                    interval,
                    until: None,
                };
                if r.check(first).is_err() {
                    continue;
                }
                tried[way] += 1;
                let all: Vec<Date> = first
                    .series(1.day())
                    .take(800)
                    .filter(|d| meant(&r, first, *d))
                    .collect();
                let end = first.checked_add(799.days()).unwrap();
                // Looked at from the first, and from far into it.
                for from in [first, first.checked_add(431.days()).unwrap()] {
                    let seen = |r: &Repeat| -> Vec<Date> {
                        let days = Days::new(&zones(), from, end, "UTC").unwrap();
                        let times = day(first).times(Some(r), &days);
                        times.iter().map(|s| s.on).collect()
                    };
                    let after = |all: &[Date]| -> Vec<Date> {
                        all.iter().copied().filter(|d| *d >= from).collect()
                    };
                    assert_eq!(seen(&r), after(&all), "{r:?} from {first}");
                    r.until = Some(Until::Count { times: 3 });
                    assert_eq!(seen(&r), after(&all[..all.len().min(3)]), "{r:?} {first}");
                    let last = all[all.len() / 2];
                    r.until = Some(Until::Date { last });
                    assert_eq!(seen(&r), after(&all[..=all.len() / 2]), "{r:?} {first}");
                    r.until = None;
                }
            }
        }
    }
    assert!(tried.iter().all(|n| *n >= 12), "{tried:?}");
}

#[test]
fn a_date_that_is_not_there_is_passed_over() {
    let first = date(2027, 1, 31);
    let year = Days::new(&zones(), date(2027, 1, 1), date(2027, 12, 31), "UTC").unwrap();
    let monthly = every(Every::Month { on: MonthOn::Date });
    assert_eq!(
        on(&day(first).times(Some(&monthly), &year)),
        [
            "2027-01-31",
            "2027-03-31",
            "2027-05-31",
            "2027-07-31",
            "2027-08-31",
            "2027-10-31",
            "2027-12-31"
        ]
    );
    let leap = date(2028, 2, 29);
    let long = Days::new(&zones(), date(2028, 1, 1), date(2040, 12, 31), "UTC").unwrap();
    assert_eq!(
        on(&day(leap).times(Some(&every(Every::Year {})), &long)),
        ["2028-02-29", "2032-02-29", "2036-02-29", "2040-02-29"]
    );
}

#[test]
fn it_stays_at_its_time_of_day_as_clocks_change() {
    let weekly = |on| every(Every::Week { on: vec![on] });
    let days = Days::new(
        &zones(),
        date(2027, 3, 8),
        date(2027, 3, 21),
        "Asia/Shanghai",
    )
    .unwrap();
    let ny = timed("2027-03-01T09:00", "2027-03-01T10:00", "America/New_York");
    let times = ny.times(Some(&weekly(DayOfWeek::Mon)), &days);
    // Clocks there are put forward on 14 March.
    assert_eq!(
        times.iter().map(utc).collect::<Vec<_>>(),
        [
            ("2027-03-08T14:00:00Z".into(), "2027-03-08T15:00:00Z".into()),
            ("2027-03-15T13:00:00Z".into(), "2027-03-15T14:00:00Z".into()),
        ]
    );
    let shanghai = timed("2027-03-01T09:00", "2027-03-01T10:00", "Asia/Shanghai");
    let times = shanghai.times(Some(&weekly(DayOfWeek::Mon)), &days);
    assert_eq!(
        times.iter().map(utc).collect::<Vec<_>>(),
        [
            ("2027-03-08T01:00:00Z".into(), "2027-03-08T02:00:00Z".into()),
            ("2027-03-15T01:00:00Z".into(), "2027-03-15T02:00:00Z".into()),
        ]
    );
}

#[test]
fn an_hour_that_is_skipped_or_there_twice() {
    let zone = "America/New_York";
    let at = |start: &str, end: &str, on: Date| {
        let days = Days::new(&zones(), on, on, zone).unwrap();
        let when = timed(start, end, zone);
        when.check().unwrap();
        let times = when.times(Some(&every(Every::Day {})), &days);
        assert_eq!(times.len(), 1, "{times:?}");
        utc(&times[0])
    };
    let forward = date(2027, 3, 14);
    // 2:00 to 3:00 is not there.
    assert_eq!(
        at("2027-03-01T02:15", "2027-03-01T02:45", forward),
        ("2027-03-14T07:15:00Z".into(), "2027-03-14T07:45:00Z".into())
    );
    // It would end at 3:00, before it begins at 3:30.
    assert_eq!(
        at("2027-03-01T02:30", "2027-03-01T03:00", forward),
        ("2027-03-14T07:30:00Z".into(), "2027-03-14T08:00:00Z".into())
    );
    // 1:00 to 2:00 is there twice.
    assert_eq!(
        at("2027-11-01T01:15", "2027-11-01T01:45", date(2027, 11, 7)),
        ("2027-11-07T05:15:00Z".into(), "2027-11-07T05:45:00Z".into())
    );
}

#[test]
fn days_are_those_of_who_looks() {
    // Nine in the evening in New York is the next morning in Shanghai.
    let when = timed("2027-06-01T21:00", "2027-06-01T22:00", "America/New_York");
    let is_on = |on: Date, zone: &str| {
        !when
            .times(None, &Days::new(&zones(), on, on, zone).unwrap())
            .is_empty()
    };
    assert!(is_on(date(2027, 6, 1), "America/New_York"));
    assert!(!is_on(date(2027, 6, 1), "Asia/Shanghai"));
    assert!(is_on(date(2027, 6, 2), "Asia/Shanghai"));
    // The same when it repeats, and across the whole width of the zones.
    let when = timed("2027-06-01T23:00", "2027-06-01T23:30", "Pacific/Pago_Pago");
    let days = Days::new(
        &zones(),
        date(2027, 6, 9),
        date(2027, 6, 9),
        "Pacific/Kiritimati",
    )
    .unwrap();
    let times = when.times(Some(&every(Every::Day {})), &days);
    assert_eq!(on(&times), ["2027-06-07"]);
    // A whole day is on its date for everyone.
    let birthday = day(date(2027, 6, 1));
    for zone in ["Pacific/Kiritimati", "Pacific/Pago_Pago"] {
        let its = Days::new(&zones(), date(2027, 6, 1), date(2027, 6, 1), zone).unwrap();
        let next = Days::new(&zones(), date(2027, 6, 2), date(2027, 6, 2), zone).unwrap();
        assert!(!birthday.times(None, &its).is_empty() && birthday.times(None, &next).is_empty());
    }
}

#[test]
fn what_ends_as_a_day_begins_is_not_on_it() {
    let when = timed("2027-06-01T22:00", "2027-06-02T00:00", "UTC");
    let on = |on: Date| {
        !when
            .times(None, &Days::new(&zones(), on, on, "UTC").unwrap())
            .is_empty()
    };
    assert!(on(date(2027, 6, 1)) && !on(date(2027, 6, 2)));
}

#[test]
fn what_goes_on_from_before_is_there() {
    let trip = When::Days {
        first: date(2027, 6, 1),
        last: date(2027, 6, 10),
    };
    let days = Days::new(&zones(), date(2027, 7, 9), date(2027, 7, 9), "UTC").unwrap();
    let monthly = every(Every::Month { on: MonthOn::Date });
    let times = trip.times(Some(&monthly), &days);
    assert_eq!(on(&times), ["2027-07-01"]);
    assert_eq!(
        times[0].when,
        When::Days {
            first: date(2027, 7, 1),
            last: date(2027, 7, 10),
        }
    );
    assert!(trip.times(None, &days).is_empty());
}

#[test]
fn a_time_is_named_by_its_date() {
    let first = date(2027, 6, 1);
    let mut daily = every(Every::Day {});
    daily.interval = 2;
    daily.until = Some(Until::Count { times: 3 });
    let has = |on| day(first).has(Some(&daily), on);
    assert!(has(first) && has(date(2027, 6, 5)));
    assert!(!has(date(2027, 5, 30)) && !has(date(2027, 6, 2)) && !has(date(2027, 6, 7)));
    assert!(day(first).has(None, first) && !day(first).has(None, date(2027, 6, 2)));
}

#[test]
fn far_off_is_no_trouble() {
    let last = date(LAST_YEAR, 12, 31);
    let after = last.tomorrow().unwrap();
    assert!(Days::new(&zones(), last, after, "UTC").is_err());
    assert!(day(after).check().is_err());
    // The longest there may be, on the last days there are, at either edge
    // of the zones.
    for zone in ["Pacific/Kiritimati", "Pacific/Pago_Pago"] {
        let days = Days::new(&zones(), date(LAST_YEAR, 12, 1), last, zone).unwrap();
        let mut when = timed("9000-12-02T23:00", "9001-12-02T23:00", zone);
        when.check().unwrap();
        for each in [
            Every::Day {},
            Every::Month { on: MonthOn::Date },
            Every::Year {},
        ] {
            assert!(!when.times(Some(&every(each)), &days).is_empty());
        }
        // It is found at once, and not counted up to from the first.
        when = day(date(1, 1, 1));
        let times = when.times(Some(&every(Every::Day {})), &days);
        assert_eq!(times.len(), 31);
    }
}

#[test]
fn what_is_no_time_is_refused() {
    let why = |when: When| when.check().unwrap_err().0;
    assert!(why(timed("2027-06-01T09:00", "2027-06-01T09:00", "UTC")).contains("ends before"));
    assert!(why(timed("2027-06-01T09:00", "2027-06-01T08:00", "UTC")).contains("ends before"));
    assert!(why(timed("2027-06-01T09:00:30", "2027-06-01T10:00", "UTC")).contains("minute"));
    assert!(why(timed("2027-06-01T09:00", "2027-06-01T10:00", "")).contains("time zone"));
    // It may be one for a newer program, so only who writes is told.
    timed("2027-06-01T09:00", "2027-06-01T10:00", "Mars/Base")
        .check()
        .unwrap();
    assert!(zones().check("Mars/Base").is_err());
    zones().check("Asia/Shanghai").unwrap();
    assert!(why(timed("2027-06-01T09:00", "2028-06-02T10:00", "UTC")).contains("longer"));
    let (first, last) = (date(2027, 6, 2), date(2027, 6, 1));
    assert!(why(When::Days { first, last }).contains("before its first"));
}

#[test]
fn what_is_no_way_to_repeat_is_refused() {
    // A Tuesday, the first of its month.
    let first = date(2027, 6, 1);
    let refused = |r: Repeat| assert!(r.check(first).is_err(), "{r:?}");
    let daily = |interval, until| Repeat {
        every: Every::Day {},
        interval,
        until,
    };
    refused(daily(0, None));
    refused(daily(101, None));
    refused(daily(1, Some(Until::Count { times: 0 })));
    refused(daily(
        1,
        Some(Until::Count {
            times: MAX_COUNT + 1,
        }),
    ));
    refused(daily(
        1,
        Some(Until::Date {
            last: date(2027, 5, 31),
        }),
    ));
    refused(every(Every::Week { on: vec![] }));
    refused(every(Every::Week {
        on: vec![DayOfWeek::Mon],
    }));
    refused(every(Every::Week {
        on: vec![DayOfWeek::Tue, DayOfWeek::Tue],
    }));
    refused(every(Every::Month {
        on: MonthOn::LastDay,
    }));
    refused(every(Every::Month {
        on: MonthOn::LastWeekday,
    }));
    daily(1, Some(Until::Date { last: first }))
        .check(first)
        .unwrap();
}

#[test]
fn it_reads_as_it_is_written() {
    let when = r#"{"type":"timed","start":"2027-06-01T09:00:00","end":"2027-06-01T10:00:00","zone":"Asia/Shanghai"}"#;
    let read: When = serde_json::from_str(when).unwrap();
    assert_eq!(
        read,
        timed("2027-06-01T09:00", "2027-06-01T10:00", "Asia/Shanghai")
    );
    assert_eq!(serde_json::to_string(&read).unwrap(), when);
    let whole = r#"{"type":"days","first":"2027-06-01","last":"2027-06-02"}"#;
    let read: When = serde_json::from_str(whole).unwrap();
    assert_eq!(serde_json::to_string(&read).unwrap(), whole);
    let repeats = [
        r#"{"every":{"type":"day"}}"#,
        r#"{"every":{"type":"week","on":["mon","thu"]},"interval":2,"until":{"type":"count","times":10}}"#,
        r#"{"every":{"type":"month","on":"last_weekday"},"until":{"type":"date","last":"2028-01-31"}}"#,
        r#"{"every":{"type":"year"}}"#,
    ];
    for text in repeats {
        let read: Repeat = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), text);
    }
    // What is not known is refused, and not passed over: it may have changed
    // the meaning.
    for text in [
        r#"{"every":{"type":"day","except":["sat"]}}"#,
        r#"{"every":{"type":"hour"}}"#,
        r#"{"every":{"type":"day"},"skip":1}"#,
    ] {
        assert!(serde_json::from_str::<Repeat>(text).is_err(), "{text}");
    }
}
