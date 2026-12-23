//! The calendars of the home's people and its agents, as the Kuri Link app
//! `calendar`.
//!
//! Who may use it, and whom they may reach, is [`crate::home`]'s to say, as
//! for chat, by the service named `calendar`: [`PEOPLE`] answers with whom
//! the asker may invite and share with. A minor and an agent may do neither
//! with one another, and see nothing of one another's calendars.
//!
//! Every method is a member's, those that only show something included: a
//! preview page runs changes nobody has agreed to yet.
//!
//! Nothing need be told when someone may no longer use it. What was theirs is
//! nobody's to see from that moment, for that is asked of the household each
//! time, and it is there again if they are given it back.
//!
//! Each other method takes and answers with the type of its name in
//! [`kuri_dot_calendar::api`].

use std::sync::Arc;

use kuri_dot_calendar::api::{Cursor, Follow, Told};
use kuri_dot_calendar::calendars::Updates;
use kuri_dot_calendar::{Calendars, Code, Dot, Fault, Store, Zones};
use kuri_link::{AppError, BoxFuture, Caller, OpenHandler, Service, Value, to_value};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::follow::{self, Followed, News, Streams};
use crate::home::{self, Home, Refused};
use crate::service::Residents;

pub use crate::home::{OneAgent, OnePerson, People};

/// The Kuri Link application calendars are served as.
pub const APP: &str = "calendar";

pub const PEOPLE: &str = "calendar.people";
pub const LIST: &str = "calendar.list";
pub const LOOK: &str = "calendar.look";
pub const MAKE: &str = "calendar.make";
pub const NAME: &str = "calendar.name";
pub const SHARE: &str = "calendar.share";
pub const DELETE: &str = "calendar.delete";
pub const BETWEEN: &str = "calendar.between";
pub const BUSY: &str = "calendar.busy";
pub const GET: &str = "calendar.get";
pub const ADD: &str = "calendar.add";
pub const CHANGE: &str = "calendar.change";
pub const CANCEL: &str = "calendar.cancel";
pub const ANSWER: &str = "calendar.answer";
/// Opened and not called: see [`crate::follow`].
pub const FOLLOW: &str = "calendar.follow";

/// Every method: for whoever pairs a device to narrow what it may call.
pub const METHODS: [&str; 15] = [
    PEOPLE, LIST, LOOK, MAKE, NAME, SHARE, DELETE, BETWEEN, BUSY, GET, ADD, CHANGE, CANCEL, ANSWER,
    FOLLOW,
];

/// [`PEOPLE`] takes nothing.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// Calendars, served to the home.
#[derive(Debug)]
pub struct CalendarService {
    calendars: Arc<Calendars>,
    home: Home,
    streams: Streams,
}

impl CalendarService {
    /// Calendars with their logs in `store`, for the people `residents`
    /// knows. What is followed is counted with what is in `streams`.
    pub fn new(store: Arc<dyn Store>, residents: Residents, streams: Streams) -> CalendarService {
        CalendarService::with_clock(store, residents, streams, home::now)
    }

    /// As [`CalendarService::new`], with `clock` for the time in Unix
    /// milliseconds.
    pub fn with_clock(
        store: Arc<dyn Store>,
        residents: Residents,
        streams: Streams,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> CalendarService {
        let home = Home::new(residents, APP);
        let directory = Arc::new(home.clone());
        CalendarService {
            calendars: Arc::new(Calendars::new(store, directory, Zones::default(), clock)),
            home,
            streams,
        }
    }
}

impl Service for CalendarService {
    fn call(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, AppError>> {
        Box::pin(async move {
            // Who asks is checked before what they sent is read.
            let me = &self.home.who(&caller).await.map_err(refused)?;
            let calendars = &self.calendars;
            match method.as_str() {
                PEOPLE => {
                    let Nothing {} = decode(args)?;
                    answer(self.home.people(me).await.map_err(Fault::from))
                }
                LIST => answer(calendars.list(me, decode(args)?).await),
                LOOK => answer(calendars.look(me, decode(args)?).await),
                MAKE => answer(calendars.make(me, decode(args)?).await),
                NAME => answer(calendars.name(me, decode(args)?).await),
                SHARE => answer(calendars.share(me, decode(args)?).await),
                DELETE => answer(calendars.delete(me, decode(args)?).await),
                BETWEEN => answer(calendars.between(me, decode(args)?).await),
                BUSY => answer(calendars.busy(me, decode(args)?).await),
                GET => answer(calendars.get(me, decode(args)?).await),
                ADD => answer(calendars.add(me, decode(args)?).await),
                CHANGE => answer(calendars.change(me, decode(args)?).await),
                CANCEL => answer(calendars.cancel(me, decode(args)?).await),
                ANSWER => answer(calendars.answer(me, decode(args)?).await),
                _ => Err(AppError::NoSuchMethod(method)),
            }
        })
    }

    fn accept_open(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Result<OpenHandler, AppError>> {
        Box::pin(async move {
            let me = self.home.who(&caller).await.map_err(refused)?;
            if method != FOLLOW {
                return Err(AppError::NoSuchMethod(method));
            }
            let Follow { after } = decode(args)?;
            let home = self.home.clone();
            let admitted = move || {
                let (home, caller) = (home.clone(), caller.clone());
                async move {
                    let still = home.who(&caller).await;
                    still.map(|_| ()).map_err(|r| Fault::from(r).to_string())
                }
            };
            let opened = follow::open(self.calendars.clone(), &self.streams, me, after, admitted);
            opened.await.map_err(AppError::Failed)
        })
    }

    fn method_names(&self) -> Vec<String> {
        METHODS.map(str::to_owned).to_vec()
    }
}

impl Followed for Calendars {
    type Event = Told;
    type Cursor = Cursor;

    async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<News<Calendars>, String> {
        let new = Calendars::updates(self, me, after).await;
        let Updates { told, after } = new.map_err(|fault| fault.to_string())?;
        Ok(News {
            events: told.into_iter().collect(),
            after,
            more: false,
        })
    }

    async fn changed(&self, after: &Cursor) -> Result<(), String> {
        let changed = Calendars::changed(self, after).await;
        changed.map_err(|fault| fault.to_string())
    }

    fn ready(cursor: Cursor) -> Told {
        Told::Ready { cursor }
    }

    fn heartbeat() -> Told {
        Told::Heartbeat {}
    }

    fn end(fault: String) -> Told {
        Told::End { fault }
    }

    fn too_many(why: &str) -> String {
        Fault::new(Code::TooManyStreams, why).to_string()
    }
}

impl From<Refused> for Fault {
    fn from(refused: Refused) -> Fault {
        match refused {
            Refused::NotMember(why) => Fault::new(Code::NotMember, why),
            Refused::BadId(bad) => bad.into(),
            Refused::Storage(e) => Fault::new(Code::Storage, e.to_string()),
        }
    }
}

fn refused(refused: Refused) -> AppError {
    failed(refused.into())
}

fn decode<T: DeserializeOwned>(args: Value) -> Result<T, AppError> {
    home::decode(args, |message| Fault::parse(message).is_some())
}

fn answer<T: Serialize>(answer: Result<T, Fault>) -> Result<Value, AppError> {
    to_value(&answer.map_err(failed)?)
}

fn failed(fault: Fault) -> AppError {
    AppError::Failed(fault.to_string())
}

#[cfg(test)]
mod tests {
    use kuri_dot_calendar::{CalendarId, Event, Level, What, When, With, api};
    use kuri_link::from_value;

    use super::*;
    use crate::chat::{self, ChatService};
    use crate::files::Folder;
    use crate::follow::MAX_OF_ONE;
    use crate::household::Change;
    use crate::logs::Logs;
    use crate::samples::{Books, Home, caller, dot, text, who};

    /// See [`Home::new`] for who is in it.
    fn home() -> Home<CalendarService> {
        Home::new(APP, |household: &Books| {
            let logs = Arc::new(Logs::in_memory());
            CalendarService::new(logs, household.residents(), Streams::default())
        })
    }

    async fn ask<T: DeserializeOwned>(
        home: &Home<CalendarService>,
        name: &str,
        method: &str,
        args: &impl Serialize,
    ) -> Result<T, Code> {
        let args = to_value(args).unwrap();
        let calendars = home.service.clone();
        match calendars.call(who(name), method.into(), args).await {
            Ok(reply) => Ok(from_value(reply).unwrap()),
            Err(AppError::Failed(message)) => Err(Fault::parse(&message).expect(&message).code),
            other => panic!("not a fault of a calendar's: {other:?}"),
        }
    }

    async fn own(home: &Home<CalendarService>, name: &str) -> CalendarId {
        let list = ask(home, name, LIST, &api::List::default()).await;
        let list: api::Calendars = list.unwrap();
        list.calendars[0].id.clone()
    }

    /// Lunch on 6 January 2026, with `guest`.
    fn lunch(calendar: &CalendarId, id: &str, guest: &str) -> api::Add {
        let at = |hour| jiff::civil::date(2026, 1, 6).at(hour, 0, 0, 0);
        api::Add {
            calendar: calendar.clone(),
            id: id.parse().unwrap(),
            event: Event {
                what: What {
                    title: "lunch".into(),
                    when: When::Timed {
                        start: at(12),
                        end: at(13),
                        zone: "Europe/Paris".into(),
                    },
                    place: String::new(),
                    notes: String::new(),
                    private: false,
                    free: false,
                    remind: vec![],
                },
                repeat: None,
                guests: vec![dot(guest)],
            },
        }
    }

    async fn share(home: &Home<CalendarService>, by: &str, whose: &CalendarId, with: &str) {
        let share = api::Share {
            calendar: whose.clone(),
            id: format!("with-{with}").parse().unwrap(),
            with: With::Dot { dot: dot(with) },
            level: Some(Level::Write),
        };
        let _: api::CalendarView = ask(home, by, SHARE, &share).await.unwrap();
    }

    /// What is on it that day, as `by` sees it; none for what is only there.
    async fn titles(
        home: &Home<CalendarService>,
        by: &str,
        on: &CalendarId,
    ) -> Vec<Option<String>> {
        let day = jiff::civil::date(2026, 1, 6);
        let between = api::Between {
            first: day,
            last: day,
            zone: "Europe/Paris".into(),
            calendars: Some(vec![on.clone()]),
            from: 0,
        };
        let times: api::Times = ask(home, by, BETWEEN, &between).await.unwrap();
        let title = |t: api::TimeView| t.what.map(|what| what.title);
        times.times.into_iter().map(title).collect()
    }

    fn busy(of: &str) -> api::Busy {
        let day = jiff::civil::date(2026, 1, 6);
        api::Busy {
            dots: vec![dot(of)],
            first: day,
            last: day,
            zone: "Europe/Paris".into(),
        }
    }

    #[tokio::test]
    async fn only_the_homes_people_and_agents_ask() {
        let home = home();
        let preview = caller(vec![
            ("person", text("ana")),
            ("role", text("preview")),
            ("household", Value::Bool(true)),
        ]);
        for asker in [preview, who("setup"), who("nobody")] {
            for method in METHODS {
                let args = Value::Map(vec![]);
                let calendars = home.service.clone();
                let answer = calendars.call(asker.clone(), method.into(), args).await;
                let Err(AppError::Failed(message)) = answer else {
                    panic!("{method}: {answer:?}")
                };
                assert!(message.starts_with("not_member: "), "{method}: {message}");
            }
        }
        for name in ["ana", "cy", "helper"] {
            own(&home, name).await;
        }
    }

    #[tokio::test]
    async fn a_minor_and_an_agent_are_kept_apart() {
        let home = home();
        for (one, other) in [("cy", "helper"), ("helper", "cy")] {
            let mine = own(&home, one).await;
            let invite = lunch(&mine, "e", other);
            let refused = ask::<api::EventView>(&home, one, ADD, &invite).await;
            assert_eq!(refused.unwrap_err(), Code::Unreachable);
            let share = api::Share {
                calendar: mine.clone(),
                id: "s".parse().unwrap(),
                with: With::Dot { dot: dot(other) },
                level: Some(Level::Read),
            };
            let refused = ask::<api::CalendarView>(&home, one, SHARE, &share).await;
            assert_eq!(refused.unwrap_err(), Code::Unreachable);
            // Not even that the other is busy.
            let seen: api::BusyTimes = ask(&home, one, BUSY, &busy(other)).await.unwrap();
            assert_eq!(seen.dots[0].busy, None);
            let look = api::Look {
                calendar: own(&home, other).await,
            };
            let refused = ask::<api::CalendarView>(&home, one, LOOK, &look).await;
            assert_eq!(refused.unwrap_err(), Code::NotFound);
        }
    }

    /// With an adult's calendar between them: cy is a minor, and helper is
    /// ana's agent.
    #[tokio::test]
    async fn a_minor_and_an_agent_do_not_meet_on_anothers_calendar() {
        for (one, other) in [("cy", "helper"), ("helper", "cy")] {
            let home = home();
            let ana = own(&home, "ana").await;
            for dot in [one, other] {
                share(&home, "ana", &ana, dot).await;
            }
            let refused = ask::<api::EventView>(&home, one, ADD, &lunch(&ana, "e", other)).await;
            assert_eq!(refused.unwrap_err(), Code::Unreachable);
            let wrote = lunch(&ana, "e", "bo");
            let _: api::EventView = ask(&home, one, ADD, &wrote).await.unwrap();
            assert_eq!(titles(&home, "ana", &ana).await, [Some("lunch".into())]);
            assert_eq!(titles(&home, one, &ana).await, [Some("lunch".into())]);
            assert_eq!(titles(&home, other, &ana).await, [None]);
        }
    }

    /// Of who was removed, the household does not say what they were.
    #[tokio::test]
    async fn what_someone_wrote_who_is_gone_stays_where_it_was_let_in() {
        let mut home = home();
        let cy = own(&home, "cy").await;
        let ana = own(&home, "ana").await;
        for (whose, name) in [(&cy, "cy"), (&ana, "ana")] {
            share(&home, name, whose, "bo").await;
            let wrote = lunch(whose, "e", "bo");
            let _: api::EventView = ask(&home, "bo", ADD, &wrote).await.unwrap();
        }
        for dot in ["cy", "helper"] {
            share(&home, "ana", &ana, dot).await;
            assert_eq!(titles(&home, dot, &ana).await, [Some("lunch".into())]);
        }
        home.change(Change::RemovePerson {
            person: "bo".parse().unwrap(),
        });
        // On one's own calendar it is there as before.
        assert_eq!(titles(&home, "cy", &cy).await, [Some("lunch".into())]);
        assert_eq!(titles(&home, "ana", &ana).await, [Some("lunch".into())]);
        // On another's, a minor cannot be told whether an agent wrote it, nor
        // an agent whether a minor did.
        for dot in ["cy", "helper"] {
            assert_eq!(titles(&home, dot, &ana).await, [None]);
        }
    }

    #[tokio::test]
    async fn whoever_has_no_calendar_any_more_is_not_there() {
        let mut home = home();
        let ana = own(&home, "ana").await;
        let invite = lunch(&ana, "e", "bo");
        let _: api::EventView = ask(&home, "ana", ADD, &invite).await.unwrap();
        let seen: api::BusyTimes = ask(&home, "ana", BUSY, &busy("bo")).await.unwrap();
        assert_eq!(seen.dots[0].busy.as_ref().map(Vec::len), Some(1));

        // The home says which services it runs, and bo is not given this one.
        let service: crate::household::Name = APP.parse().unwrap();
        home.change(Change::AddService {
            service: service.clone(),
        });
        let list = api::List::default();
        let refused = ask::<api::Calendars>(&home, "bo", LIST, &list).await;
        assert_eq!(refused.unwrap_err(), Code::NotMember);
        let seen: api::BusyTimes = ask(&home, "ana", BUSY, &busy("bo")).await.unwrap();
        assert_eq!(seen.dots[0].busy, None);
        let again = lunch(&ana, "f", "bo");
        let refused = ask::<api::EventView>(&home, "ana", ADD, &again).await;
        assert_eq!(refused.unwrap_err(), Code::Unreachable);

        // Given it, he has what he had.
        home.change(Change::Grant {
            person: "bo".parse().unwrap(),
            service,
        });
        let seen: api::BusyTimes = ask(&home, "bo", BUSY, &busy("bo")).await.unwrap();
        assert_eq!(seen.dots[0].busy.as_ref().map(Vec::len), Some(1));
    }

    /// They share one connection to the gateway, which takes only so many.
    #[tokio::test]
    async fn streams_are_counted_with_chats() {
        let streams = Streams::default();
        let dir = tempfile::tempdir().unwrap();
        let mut chats = None;
        let home = Home::new(APP, |household: &Books| {
            let logs = || Arc::new(Logs::in_memory());
            let files = Folder::open(dir.path()).unwrap();
            let chat = ChatService::new(logs(), files, household.residents());
            chats = Some(Arc::new(chat.sharing(streams.clone())));
            CalendarService::new(logs(), household.residents(), streams.clone())
        });
        let chats = chats.unwrap();
        let mut open = Vec::new();
        for _ in 0..MAX_OF_ONE {
            let args = || Value::Map(vec![]);
            let chat = chats.clone();
            let chat = chat.accept_open(who("ana"), chat::FOLLOW.into(), args());
            let calendars = home.service.clone();
            let calendar = calendars.accept_open(who("ana"), FOLLOW.into(), args());
            for opened in [chat.await, calendar.await] {
                open.push(opened.unwrap_or_else(|e| panic!("not opened: {e:?}")));
            }
        }
        assert_eq!(streams.count(), MAX_OF_ONE);
    }
}
