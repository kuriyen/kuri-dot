//! Chat between the home's people, as the Kuri Link app `chat`.
//!
//! **Who.** A person, from the app or its page, by the claims the gateway
//! puts on their device's request: `person`, a `role` of `app` or `page`,
//! and `household`. A claim that is missing or says anything else is
//! refused. The claims say who asks; that they still live here is asked of
//! the household itself, which may have changed since the gateway last
//! heard. No name in a request's arguments is ever read as the caller.
//!
//! Every method is a member's, the ones that only show something included:
//! a preview page runs changes nobody has agreed to yet, and may call what
//! merely reads. It must not read what the home says to one another.
//!
//! **Whom.** Everyone in the household may reach everyone in it.
//!
//! Each method takes and answers with the type of its name in
//! [`kuri_dot_chat::api`].

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kuri_dot_chat::chat::Apart;
use kuri_dot_chat::{Chat, Code, Directory, Dot, Fault, Store, StoreError};
use kuri_link::{AppError, BoxFuture, Caller, Role, Service, Value, to_value};
use serde::de::DeserializeOwned;

use crate::service::Residents;

/// The Kuri Link application chat is served as.
pub const APP: &str = "chat";

pub const DIRECT: &str = "chat.direct";
pub const GROUP: &str = "chat.group";
pub const ADD: &str = "chat.add";
pub const GET: &str = "chat.get";
pub const LIST: &str = "chat.list";
pub const MESSAGES: &str = "chat.messages";
pub const SAY: &str = "chat.say";
pub const EDIT: &str = "chat.edit";
pub const RECALL: &str = "chat.recall";
pub const READ: &str = "chat.read";

/// Every method, each a member's: for whoever pairs a device to widen or
/// narrow what it may call.
pub const METHODS: [&str; 10] = [
    DIRECT, GROUP, ADD, GET, LIST, MESSAGES, SAY, EDIT, RECALL, READ,
];

/// Chat, served to the home.
#[derive(Debug)]
pub struct ChatService {
    chat: Chat,
    residents: Residents,
}

impl ChatService {
    /// Chat with its logs in `store`, for the people `residents` knows.
    pub fn new(store: Arc<dyn Store>, residents: Residents) -> ChatService {
        ChatService {
            chat: Chat::new(store, Arc::new(Home(residents.clone())), now),
            residents,
        }
    }

    /// The person asking, if they are one who may.
    async fn who(&self, caller: &Caller) -> Result<Dot, AppError> {
        let refused = || {
            failed(Fault::new(
                Code::NotMember,
                "chat is for the home's people, from the app or its page",
            ))
        };
        let person = caller.person().ok_or_else(refused)?;
        if !matches!(caller.role(), Some(Role::App | Role::Page)) || !in_household(&caller.claims) {
            return Err(refused());
        }
        let dot: Dot = person.as_str().parse().map_err(failed)?;
        match missing(&self.residents, vec![dot.clone()]).await {
            Ok(None) => Ok(dot),
            Ok(Some(_)) => Err(refused()),
            Err(e) => Err(failed(Fault::new(Code::Storage, e.to_string()))),
        }
    }
}

impl Service for ChatService {
    fn call(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, AppError>> {
        Box::pin(async move {
            // Who asks is checked before what they sent is read.
            let me = &self.who(&caller).await?;
            let chat = &self.chat;
            match method.as_str() {
                DIRECT => answer(chat.direct(me, decode(args)?).await),
                GROUP => answer(chat.group(me, decode(args)?).await),
                ADD => answer(chat.add(me, decode(args)?).await),
                GET => answer(chat.get(me, decode(args)?).await),
                LIST => answer(chat.list(me, decode(args)?).await),
                MESSAGES => answer(chat.messages(me, decode(args)?).await),
                SAY => answer(chat.say(me, decode(args)?).await),
                EDIT => answer(chat.edit(me, decode(args)?).await),
                RECALL => answer(chat.recall(me, decode(args)?).await),
                READ => answer(chat.read(me, decode(args)?).await),
                _ => Err(AppError::NoSuchMethod(method)),
            }
        })
    }

    fn method_names(&self) -> Vec<String> {
        METHODS.map(str::to_owned).into()
    }
}

/// The household as chat's directory.
struct Home(Residents);

impl Directory for Home {
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
        Box::pin(async move {
            let gone = missing(&self.0, new.to_vec()).await?;
            Ok(gone.map(|gone| {
                let other = there.first().unwrap_or(&gone).clone();
                (gone, other)
            }))
        })
    }
}

/// The first of `dots` who does not live here now. Off the async threads:
/// the household is locked while a change to it is written to disk.
async fn missing(residents: &Residents, dots: Vec<Dot>) -> Result<Option<Dot>, StoreError> {
    let residents = residents.clone();
    tokio::task::spawn_blocking(move || dots.into_iter().find(|dot| !residents.has(dot.as_str())))
        .await
        .map_err(|e| StoreError(format!("the household: the call stopped: {e}")))
}

/// Whether the claims say, once and plainly, that this is a person of the
/// household.
fn in_household(claims: &Value) -> bool {
    let Value::Map(claims) = claims else {
        return false;
    };
    let said: Vec<&Value> = claims
        .iter()
        .filter(|(key, _)| matches!(key, Value::Text(key) if key == "household"))
        .map(|(_, value)| value)
        .collect();
    matches!(said[..], [Value::Bool(true)])
}

/// A request's arguments, read. An id that breaks its rule is refused with
/// its own fault, `bad_id`; anything else that does not read is Kuri Link's
/// bad arguments.
fn decode<T: DeserializeOwned>(args: Value) -> Result<T, AppError> {
    args.deserialized()
        .map_err(
            |ciborium::value::Error::Custom(message)| match Fault::parse(&message) {
                Some(fault) => failed(fault),
                None => AppError::BadArgs(message),
            },
        )
}

fn answer<T: serde::Serialize>(answer: Result<T, Fault>) -> Result<Value, AppError> {
    to_value(&answer.map_err(failed)?)
}

fn failed(fault: Fault) -> AppError {
    AppError::Failed(fault.to_string())
}

/// Unix milliseconds.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use kuri_dot_chat::api;
    use kuri_link::{NodeKey, Origin, from_value};

    use super::*;
    use crate::household::Change;
    use crate::logs::Logs;
    use crate::service::{Dot as Household, WriteArgs};
    use crate::store::Sqlite;

    fn text(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn caller(claims: Vec<(&str, Value)>) -> Caller {
        Caller {
            origin: Origin::Peer(NodeKey::from_bytes(&[7; 32]).public()),
            claims: Value::Map(claims.into_iter().map(|(k, v)| (text(k), v)).collect()),
        }
    }

    fn device(person: &str, role: &str) -> Caller {
        caller(vec![
            ("person", text(person)),
            ("role", text(role)),
            ("household", Value::Bool(true)),
        ])
    }

    /// A household of ana, its owner, and bo, a minor, and its chat.
    struct Home {
        household: Household,
        chat: Arc<ChatService>,
        written: std::cell::Cell<u64>,
    }

    impl Home {
        fn new() -> Home {
            let household = Household::new(Box::new(Sqlite::in_memory())).unwrap();
            let logs = Arc::new(Logs::in_memory());
            let home = Home {
                chat: Arc::new(ChatService::new(logs, household.residents())),
                household,
                written: 0.into(),
            };
            for (person, owner) in [("ana", true), ("bo", false)] {
                home.change(Change::AddPerson {
                    person: person.parse().unwrap(),
                    minor: !owner,
                    owner,
                });
            }
            home
        }

        fn change(&self, change: Change) {
            let setup = caller(vec![("service", text("setup")), ("role", text("service"))]);
            let after = self.written.get();
            self.household
                .write(&setup, WriteArgs { after, change })
                .unwrap();
            self.written.set(after + 1);
        }

        async fn ask<A: serde::Serialize>(
            &self,
            caller: Caller,
            method: &str,
            args: &A,
        ) -> Result<Value, AppError> {
            let args = to_value(args).unwrap();
            self.chat.clone().call(caller, method.into(), args).await
        }
    }

    fn code(answer: Result<Value, AppError>) -> Code {
        match answer {
            Err(AppError::Failed(message)) => Fault::parse(&message).expect(&message).code,
            other => panic!("not a fault of chat's: {other:?}"),
        }
    }

    fn with(person: &str) -> api::Direct {
        api::Direct {
            with: person.parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn only_the_homes_people_from_the_app_or_its_page() {
        let home = Home::new();
        for role in ["app", "page"] {
            home.ask(device("ana", role), DIRECT, &with("bo"))
                .await
                .unwrap();
        }
        let claims = |household: Vec<(&'static str, Value)>| {
            let mut claims = vec![("person", text("ana")), ("role", text("app"))];
            claims.extend(household);
            caller(claims)
        };
        for refused in [
            device("ana", "preview"),
            device("ana", "setup"),
            device("cy", "app"),
            claims(vec![]),
            claims(vec![("household", Value::Bool(false))]),
            claims(vec![("household", text("true"))]),
            claims(vec![
                ("household", Value::Bool(true)),
                ("household", Value::Bool(false)),
            ]),
            caller(vec![
                ("person", text("ana")),
                ("household", Value::Bool(true)),
            ]),
            caller(vec![("service", text("setup")), ("role", text("service"))]),
            caller(vec![]),
        ] {
            for method in METHODS {
                let answer = home.ask(refused.clone(), method, &with("bo")).await;
                assert_eq!(code(answer), Code::NotMember, "{method}: {refused:?}");
            }
        }
    }

    #[tokio::test]
    async fn someone_removed_is_out_at_once() {
        let home = Home::new();
        let said = home.ask(device("ana", "app"), DIRECT, &with("bo")).await;
        let direct: api::ConversationView = from_value(said.unwrap()).unwrap();
        let group = api::Group {
            id: "g".parse().unwrap(),
            name: "g".into(),
            description: String::new(),
            members: vec!["bo".parse().unwrap()],
        };
        let made = home.ask(device("ana", "app"), GROUP, &group).await;
        let made: api::ConversationView = from_value(made.unwrap()).unwrap();
        home.change(Change::RemovePerson {
            person: "bo".parse().unwrap(),
        });

        // The gateway may not have heard yet, and still vouch for them.
        let bo = home
            .ask(device("bo", "app"), LIST, &api::List::default())
            .await;
        assert_eq!(code(bo), Code::NotMember);
        let say = |to: &api::ConversationView| api::Say {
            conversation: to.id.clone(),
            id: "m".parse().unwrap(),
            blocks: vec![kuri_dot_chat::Block::MentionAll {}],
            reply_to: None,
        };
        let ana = home.ask(device("ana", "app"), SAY, &say(&direct)).await;
        assert_eq!(code(ana), Code::Unreachable);
        let ana = home.ask(device("ana", "app"), DIRECT, &with("cy")).await;
        assert_eq!(code(ana), Code::Unreachable);

        // The group goes on, and takes in others.
        home.change(Change::AddPerson {
            person: "di".parse().unwrap(),
            minor: false,
            owner: false,
        });
        home.ask(device("ana", "app"), SAY, &say(&made))
            .await
            .unwrap();
        let add = api::Add {
            conversation: made.id,
            id: "a".parse().unwrap(),
            members: vec!["di".parse().unwrap()],
        };
        home.ask(device("ana", "app"), ADD, &add).await.unwrap();
    }

    #[tokio::test]
    async fn what_does_not_read_is_told_apart() {
        let home = Home::new();
        let ask = async |method: &str, args: Value| {
            home.chat
                .clone()
                .call(device("ana", "app"), method.into(), args)
                .await
        };
        let map = |key: &str, value: &str| Value::Map(vec![(text(key), text(value))]);
        assert_eq!(code(ask(DIRECT, map("with", "")).await), Code::BadId);
        assert!(matches!(
            ask(DIRECT, map("to", "bo")).await,
            Err(AppError::BadArgs(_))
        ));
        assert!(matches!(
            ask("chat.nothing", map("with", "bo")).await,
            Err(AppError::NoSuchMethod(_))
        ));
        assert_eq!(home.chat.method_names(), METHODS);
    }
}
