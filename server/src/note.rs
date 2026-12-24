//! The notes of the home's people and its agents, as the Kuri Link app
//! `note`.
//!
//! Who may use it, and whom they may reach, is [`crate::home`]'s to say, as
//! for chat, by the service named `note`: [`PEOPLE`] answers with whom the
//! asker may share with. A minor and an agent share no note, and read nothing
//! the other wrote in one.
//!
//! Every method is a member's, those that only show something included: a
//! preview page runs changes nobody has agreed to yet.
//!
//! Nothing need be told when someone may no longer use it. Their notes are
//! nobody's to see from that moment but those they shared, which stay with
//! whom they were shared with; and all are there again if they are given it
//! back.
//!
//! Each other method takes and answers with the type of its name in
//! [`kuri_dot_note::api`].

use std::sync::Arc;

use kuri_dot_note::api::{Cursor, Follow, Told};
use kuri_dot_note::notes::Updates;
use kuri_dot_note::{Code, Dot, Fault, Notes, Store};
use kuri_link::{AppError, BoxFuture, Caller, OpenHandler, Service, Value, to_value};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::follow::{self, Followed, News, Streams};
use crate::home::{self, Home, Refused};
use crate::service::Residents;

pub use crate::home::{OneAgent, OnePerson, People};

/// The Kuri Link application notes are served as.
pub const APP: &str = "note";

pub const PEOPLE: &str = "note.people";
pub const LIST: &str = "note.list";
pub const GET: &str = "note.get";
pub const MAKE: &str = "note.make";
pub const TITLE: &str = "note.title";
pub const WRITE: &str = "note.write";
pub const ADD: &str = "note.add";
pub const REWORD: &str = "note.reword";
pub const TICK: &str = "note.tick";
pub const MOVE: &str = "note.move";
pub const REMOVE: &str = "note.remove";
pub const SHARE: &str = "note.share";
pub const UNSHARE: &str = "note.unshare";
pub const DELETE: &str = "note.delete";
/// Opened and not called: see [`crate::follow`].
pub const FOLLOW: &str = "note.follow";

/// Every method: for whoever pairs a device to narrow what it may call.
pub const METHODS: [&str; 15] = [
    PEOPLE, LIST, GET, MAKE, TITLE, WRITE, ADD, REWORD, TICK, MOVE, REMOVE, SHARE, UNSHARE, DELETE,
    FOLLOW,
];

/// [`PEOPLE`] takes nothing.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// Notes, served to the home.
#[derive(Debug)]
pub struct NoteService {
    notes: Arc<Notes>,
    home: Home,
    streams: Streams,
}

impl NoteService {
    /// Notes with their logs in `store`, for the people `residents`
    /// knows. What is followed is counted with what is in `streams`.
    pub fn new(store: Arc<dyn Store>, residents: Residents, streams: Streams) -> NoteService {
        NoteService::with_clock(store, residents, streams, home::now)
    }

    /// As [`NoteService::new`], with `clock` for the time in Unix
    /// milliseconds.
    pub fn with_clock(
        store: Arc<dyn Store>,
        residents: Residents,
        streams: Streams,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> NoteService {
        let home = Home::new(residents, APP);
        let directory = Arc::new(home.clone());
        NoteService {
            notes: Arc::new(Notes::new(store, directory, clock)),
            home,
            streams,
        }
    }
}

impl Service for NoteService {
    fn call(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, AppError>> {
        Box::pin(async move {
            // Who asks is checked before what they sent is read.
            let me = &self.home.who(&caller).await.map_err(refused)?;
            let notes = &self.notes;
            match method.as_str() {
                PEOPLE => {
                    let Nothing {} = decode(args)?;
                    answer(self.home.people(me).await.map_err(Fault::from))
                }
                LIST => answer(notes.list(me, decode(args)?).await),
                GET => answer(notes.get(me, decode(args)?).await),
                MAKE => answer(notes.make(me, decode(args)?).await),
                TITLE => answer(notes.title(me, decode(args)?).await),
                WRITE => answer(notes.write(me, decode(args)?).await),
                ADD => answer(notes.add(me, decode(args)?).await),
                REWORD => answer(notes.reword(me, decode(args)?).await),
                TICK => answer(notes.tick(me, decode(args)?).await),
                MOVE => answer(notes.move_item(me, decode(args)?).await),
                REMOVE => answer(notes.remove(me, decode(args)?).await),
                SHARE => answer(notes.share(me, decode(args)?).await),
                UNSHARE => answer(notes.unshare(me, decode(args)?).await),
                DELETE => answer(notes.delete(me, decode(args)?).await),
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
            let opened = follow::open(self.notes.clone(), &self.streams, me, after, admitted);
            opened.await.map_err(AppError::Failed)
        })
    }

    fn method_names(&self) -> Vec<String> {
        METHODS.map(str::to_owned).to_vec()
    }
}

impl Followed for Notes {
    type Event = Told;
    type Cursor = Cursor;

    async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<News<Notes>, String> {
        let new = Notes::updates(self, me, after).await;
        let Updates { told, after } = new.map_err(|fault| fault.to_string())?;
        Ok(News {
            events: told.into_iter().collect(),
            after,
            more: false,
        })
    }

    async fn changed(&self, after: &Cursor) -> Result<(), String> {
        let changed = Notes::changed(self, after).await;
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
    use kuri_dot_note::{NoteId, What, api};
    use kuri_link::from_value;

    use super::*;
    use crate::household::Change;
    use crate::logs::Logs;
    use crate::samples::{Books, Home, caller, dot, text, who};

    /// See [`Home::new`] for who is in it.
    fn home() -> Home<NoteService> {
        Home::new(APP, |household: &Books| {
            let logs = Arc::new(Logs::in_memory());
            NoteService::new(logs, household.residents(), Streams::default())
        })
    }

    async fn ask<T: DeserializeOwned>(
        home: &Home<NoteService>,
        name: &str,
        method: &str,
        args: &impl Serialize,
    ) -> Result<T, Code> {
        let args = to_value(args).unwrap();
        let notes = home.service.clone();
        match notes.call(who(name), method.into(), args).await {
            Ok(reply) => Ok(from_value(reply).unwrap()),
            Err(AppError::Failed(message)) => Err(Fault::parse(&message).expect(&message).code),
            other => panic!("not a fault of a note's: {other:?}"),
        }
    }

    async fn make(home: &Home<NoteService>, by: &str) -> NoteId {
        let make = api::Make {
            id: "n".parse().unwrap(),
            title: "groceries".into(),
            what: What::Text {
                text: "milk".into(),
            },
        };
        let made: api::Changed = ask(home, by, MAKE, &make).await.unwrap();
        made.note.unwrap().id
    }

    async fn share(
        home: &Home<NoteService>,
        by: &str,
        note: &NoteId,
        with: &str,
    ) -> Result<(), Code> {
        let share = api::Share {
            note: note.clone(),
            id: format!("with-{with}").parse().unwrap(),
            with: dot(with),
        };
        let shared: Result<api::Changed, Code> = ask(home, by, SHARE, &share).await;
        shared.map(|_| ())
    }

    async fn sees(home: &Home<NoteService>, name: &str, note: &NoteId) -> Result<(), Code> {
        let get = api::Get { note: note.clone() };
        let seen: Result<api::NoteView, Code> = ask(home, name, GET, &get).await;
        seen.map(|_| ())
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
                let notes = home.service.clone();
                let answer = notes.call(asker.clone(), method.into(), args).await;
                let Err(AppError::Failed(message)) = answer else {
                    panic!("{method}: {answer:?}")
                };
                assert!(message.starts_with("not_member: "), "{method}: {message}");
            }
        }
        for name in ["ana", "cy", "helper"] {
            let list = api::List::default();
            let list: api::Notes = ask(&home, name, LIST, &list).await.unwrap();
            assert_eq!(list.notes, []);
        }
    }

    /// cy is a minor, and helper is ana's agent.
    #[tokio::test]
    async fn a_minor_and_an_agent_share_no_note() {
        for (one, other) in [("cy", "helper"), ("helper", "cy")] {
            let home = home();
            let mine = make(&home, one).await;
            let refused = share(&home, one, &mine, other).await;
            assert_eq!(refused, Err(Code::Unreachable));
            let hers = make(&home, "ana").await;
            share(&home, "ana", &hers, one).await.unwrap();
            sees(&home, one, &hers).await.unwrap();
            let refused = share(&home, "ana", &hers, other).await;
            assert_eq!(refused, Err(Code::Unreachable));
        }
    }

    #[tokio::test]
    async fn an_agent_has_none_of_its_persons_notes() {
        let home = home();
        let note = make(&home, "ana").await;
        assert_eq!(sees(&home, "helper", &note).await, Err(Code::NotFound));
        share(&home, "ana", &note, "helper").await.unwrap();
        sees(&home, "helper", &note).await.unwrap();
    }

    #[tokio::test]
    async fn who_is_said_to_be_a_minor_reads_nothing_more_of_an_agents() {
        let mut home = home();
        let note = make(&home, "ana").await;
        for name in ["bo", "helper"] {
            share(&home, "ana", &note, name).await.unwrap();
            sees(&home, name, &note).await.unwrap();
        }
        home.change(Change::SetMinor {
            person: "bo".parse().unwrap(),
            minor: true,
        });
        for name in ["bo", "helper"] {
            assert_eq!(sees(&home, name, &note).await, Err(Code::NotFound));
        }
        sees(&home, "ana", &note).await.unwrap();
    }

    #[tokio::test]
    async fn what_someone_shared_stays_when_they_are_gone() {
        let mut home = home();
        let note = make(&home, "bo").await;
        for name in ["ana", "cy"] {
            share(&home, "bo", &note, name).await.unwrap();
        }
        home.change(Change::RemovePerson {
            person: "bo".parse().unwrap(),
        });
        for name in ["ana", "cy"] {
            sees(&home, name, &note).await.unwrap();
        }
    }

    #[tokio::test]
    async fn whoever_has_no_notes_any_more_is_not_there() {
        let mut home = home();
        let hers = make(&home, "ana").await;
        let his = make(&home, "bo").await;
        // The home says which services it runs, and bo is not given this one.
        let service: crate::household::Name = APP.parse().unwrap();
        home.change(Change::AddService {
            service: service.clone(),
        });
        assert_eq!(sees(&home, "bo", &his).await, Err(Code::NotMember));
        let refused = share(&home, "ana", &hers, "bo").await;
        assert_eq!(refused, Err(Code::Unreachable));
        // Given it, he has what he had.
        home.change(Change::Grant {
            person: "bo".parse().unwrap(),
            service,
        });
        sees(&home, "bo", &his).await.unwrap();
        share(&home, "ana", &hers, "bo").await.unwrap();
    }
}
