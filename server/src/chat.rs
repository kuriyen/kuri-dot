//! Chat between the home's people and its agents, as the Kuri Link app
//! `chat`.
//!
//! Who may use it, and whom they may reach, is [`crate::home`]'s to say:
//! [`PEOPLE`] answers with that, for it is the household's to know and not
//! chat's.
//!
//! Every method but one is a member's, the ones that only show something
//! included: a preview page runs changes nobody has agreed to yet, and may
//! call what merely reads. It must not read what the home says to one
//! another. The one is [`FORGET`], which is setup's alone.
//!
//! Each other method takes and answers with the type of its name in
//! [`kuri_dot_chat::api`].

use std::io::{Seek, SeekFrom};
use std::sync::Arc;
use std::time::Duration;

use kuri_dot_chat::api::{Cursor, Download, Event, Follow, Upload};
use kuri_dot_chat::chat::Updates;
use kuri_dot_chat::{Chat, Code, Dot, Fault, Store, StoreError};
use kuri_link::{AppError, BoxFuture, Caller, OpenHandler, Service, Value, to_value};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::files::Folder;
use crate::follow::{self, Followed, News, Streams};
use crate::home::{self, Home, Refused};
use crate::household::Name;
use crate::service::{Residents, is_setup};
use crate::transfer::{self, Transfers};

pub use crate::home::{OneAgent, OnePerson, People};

/// The Kuri Link application chat is served as.
pub const APP: &str = "chat";

pub const PEOPLE: &str = "chat.people";
pub const DIRECT: &str = "chat.direct";
pub const GROUP: &str = "chat.group";
pub const ADD: &str = "chat.add";
pub const REMOVE: &str = "chat.remove";
pub const GET: &str = "chat.get";
pub const LIST: &str = "chat.list";
pub const MESSAGES: &str = "chat.messages";
pub const SAY: &str = "chat.say";
pub const EDIT: &str = "chat.edit";
pub const RECALL: &str = "chat.recall";
pub const REACT: &str = "chat.react";
pub const READ: &str = "chat.read";
pub const CHANGES: &str = "chat.changes";
/// These three are opened and not called. For the first see
/// [`crate::follow`], for the others [`crate::transfer`].
pub const FOLLOW: &str = "chat.follow";
pub const UPLOAD: &str = "chat.upload";
pub const DOWNLOAD: &str = "chat.download";

/// Setup's, once a person may no longer use chat: takes [`Forget`], and
/// answers with nothing, said as an empty map.
pub const FORGET: &str = "chat.forget";

/// Every member's method: for whoever pairs a device to widen or narrow what
/// it may call.
pub const METHODS: [&str; 17] = [
    PEOPLE, DIRECT, GROUP, ADD, REMOVE, GET, LIST, MESSAGES, SAY, EDIT, RECALL, REACT, READ,
    CHANGES, FOLLOW, UPLOAD, DOWNLOAD,
];

/// How often the files no message has are cleared away.
const SWEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// [`FORGET`]: the change to the household numbered `number` took chat from
/// `person`, or took them out of it.
///
/// They and their agents are taken out of every group, and whoever else the
/// household has no longer; what they follow is closed. What they said stays,
/// and their direct conversations: those are the others' as well.
///
/// What they may now is the household's to say, and not the number's: it does
/// nothing if they have chat, so it may arrive late, when they were given it
/// back, and be asked as often as whoever asks likes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forget {
    pub person: Name,
    /// Says which change it is asked for, and decides nothing.
    pub number: u64,
}

/// [`PEOPLE`] takes nothing, and [`FORGET`] answers with it, said as an
/// empty map.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// What opening a stream comes to.
type Opened = Result<OpenHandler, AppError>;

/// Chat, served to the home.
pub struct ChatService {
    chat: Arc<Chat>,
    files: Folder,
    home: Home,
    streams: Streams,
    transfers: Transfers,
}

impl std::fmt::Debug for ChatService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatService").finish_non_exhaustive()
    }
}

impl ChatService {
    /// Chat with its logs in `store` and its files in `files`, for the
    /// people `residents` knows.
    pub fn new(store: Arc<dyn Store>, files: Folder, residents: Residents) -> ChatService {
        ChatService::with_clock(store, files, residents, home::now)
    }

    /// As [`ChatService::new`], with `clock` for the time in Unix
    /// milliseconds.
    pub fn with_clock(
        store: Arc<dyn Store>,
        files: Folder,
        residents: Residents,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> ChatService {
        let home = Home::new(residents, APP);
        ChatService {
            chat: Arc::new(Chat::new(
                store,
                Arc::new(files.clone()),
                Arc::new(home.clone()),
                clock,
            )),
            files,
            home,
            streams: Streams::default(),
            transfers: Transfers::default(),
        }
    }

    /// Counts what is followed here with what is in `streams`.
    pub fn sharing(mut self, streams: Streams) -> ChatService {
        self.streams = streams;
        self
    }

    /// Clears away the files no message has, now and then, for as long as it
    /// is run beside the service.
    pub fn sweeping(&self) -> impl Future<Output = ()> + Send + use<> {
        let chat = self.chat.clone();
        async move {
            loop {
                if let Err(fault) = chat.sweep().await {
                    eprintln!("clearing away files: {fault}");
                }
                tokio::time::sleep(SWEEP).await;
            }
        }
    }

    async fn follow(self: Arc<Self>, caller: Caller, me: Dot, args: Value) -> Opened {
        let Follow { after } = decode(args)?;
        let home = self.home.clone();
        let admitted = move || {
            let (home, caller) = (home.clone(), caller.clone());
            async move { home.who(&caller).await.map(|_| ()).map_err(told) }
        };
        let opened = follow::open(self.chat.clone(), &self.streams, me, after, admitted);
        opened.await.map_err(AppError::Failed)
    }

    async fn upload(self: Arc<Self>, me: Dot, args: Value) -> Opened {
        let ask: Upload = decode(args)?;
        self.chat.may_upload(&me, &ask).await.map_err(failed)?;
        let place = self.transfers.begin(&me).map_err(failed)?;
        let file = self.files.begin(ask.size).await.map_err(failed)?;
        Ok(Box::new(move |duplex| {
            Box::pin(async move { transfer::take(&self.files, &ask, file, duplex, place).await })
        }))
    }

    async fn download(self: Arc<Self>, me: Dot, args: Value) -> Opened {
        let ask: Download = decode(args)?;
        self.chat.may_download(&me, &ask).await.map_err(failed)?;
        let place = self.transfers.begin(&me).map_err(failed)?;
        let found = self.files.read(&ask.conversation, &ask.file).await;
        let refused = |code, why: String| failed(Fault::new(code, why));
        let Some((mut file, size)) = found.map_err(storage)? else {
            return Err(refused(Code::NoFile, format!("{} is lost", ask.file)));
        };
        if ask.offset > size {
            let why = format!("byte {} is past the end, {size}", ask.offset);
            return Err(refused(Code::BadRequest, why));
        }
        // This moves no disk: it only says where the next read begins.
        file.seek(SeekFrom::Start(ask.offset)).map_err(storage)?;
        Ok(Box::new(move |duplex| {
            Box::pin(transfer::give(file, duplex, place))
        }))
    }

    async fn forget(&self, ask: Forget) -> Result<Nothing, Fault> {
        let storage = |e: StoreError| Fault::new(Code::Storage, e.to_string());
        let Forget { person, number: _ } = ask;
        let there = self.chat.in_groups().await?;
        let leaving = self.home.leaving(person, there).await.map_err(storage)?;
        if !leaving.is_empty() {
            self.chat.leave(&leaving).await?;
        }
        self.streams.wake();
        Ok(Nothing {})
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
            if method == FORGET && is_setup(&caller) {
                return answer(self.forget(decode(args)?).await);
            }
            let me = &self.home.who(&caller).await.map_err(refused)?;
            let chat = &self.chat;
            match method.as_str() {
                PEOPLE => {
                    let Nothing {} = decode(args)?;
                    answer(self.home.people(me).await.map_err(Fault::from))
                }
                DIRECT => answer(chat.direct(me, decode(args)?).await),
                GROUP => answer(chat.group(me, decode(args)?).await),
                ADD => answer(chat.add(me, decode(args)?).await),
                REMOVE => answer(chat.remove(me, decode(args)?).await),
                GET => answer(chat.get(me, decode(args)?).await),
                LIST => answer(chat.list(me, decode(args)?).await),
                MESSAGES => answer(chat.messages(me, decode(args)?).await),
                SAY => answer(chat.say(me, decode(args)?).await),
                EDIT => answer(chat.edit(me, decode(args)?).await),
                RECALL => answer(chat.recall(me, decode(args)?).await),
                REACT => answer(chat.react(me, decode(args)?).await),
                READ => answer(chat.read(me, decode(args)?).await),
                CHANGES => answer(chat.changes(me, decode(args)?).await),
                _ => Err(AppError::NoSuchMethod(method)),
            }
        })
    }

    fn accept_open(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Opened> {
        Box::pin(async move {
            let me = self.home.who(&caller).await.map_err(refused)?;
            match method.as_str() {
                FOLLOW => self.follow(caller, me, args).await,
                UPLOAD => self.upload(me, args).await,
                DOWNLOAD => self.download(me, args).await,
                _ => Err(AppError::NoSuchMethod(method)),
            }
        })
    }

    fn method_names(&self) -> Vec<String> {
        let all = METHODS.into_iter().chain([FORGET]);
        all.map(str::to_owned).collect()
    }
}

impl Followed for Chat {
    type Event = Event;
    type Cursor = Cursor;

    async fn updates(&self, me: &Dot, after: Option<&Cursor>) -> Result<News<Chat>, String> {
        let new = Chat::updates(self, me, after).await;
        let Updates {
            events,
            after,
            more,
        } = new.map_err(|fault| fault.to_string())?;
        Ok(News {
            events,
            after,
            more,
        })
    }

    async fn changed(&self, after: &Cursor) -> Result<(), String> {
        let changed = Chat::changed(self, after).await;
        changed.map_err(|fault| fault.to_string())
    }

    fn ready(cursor: Cursor) -> Event {
        Event::Ready { cursor }
    }

    fn heartbeat() -> Event {
        Event::Heartbeat {}
    }

    fn end(fault: String) -> Event {
        Event::End { fault }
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

fn told(refused: Refused) -> String {
    Fault::from(refused).to_string()
}

fn refused(refused: Refused) -> AppError {
    failed(refused.into())
}

fn decode<T: DeserializeOwned>(args: Value) -> Result<T, AppError> {
    home::decode(args, |message| Fault::parse(message).is_some())
}

fn answer<T: serde::Serialize>(answer: Result<T, Fault>) -> Result<Value, AppError> {
    to_value(&answer.map_err(failed)?)
}

fn storage(e: impl std::fmt::Display) -> AppError {
    failed(Fault::new(Code::Storage, e.to_string()))
}

fn failed(fault: Fault) -> AppError {
    AppError::Failed(fault.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use kuri_dot_chat::ConversationId;
    use kuri_dot_chat::api::{self, Cursor};
    use kuri_link::{NodeKey, Origin, from_value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};

    use super::*;
    use crate::household::Change;
    use crate::logs::Logs;
    use crate::service::{Dot as Books, WriteArgs};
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

    fn agent(name: &str, of: &str) -> Caller {
        caller(vec![
            ("agent", text(name)),
            ("for", text(of)),
            ("role", text("agent")),
        ])
    }

    /// A household of ana, its owner, and bo, a minor, and its chat.
    struct Home {
        household: Books,
        chat: Arc<ChatService>,
        written: std::cell::Cell<u64>,
        files: tempfile::TempDir,
    }

    impl Home {
        fn new() -> Home {
            let household = Books::new(Box::new(Sqlite::in_memory())).unwrap();
            let logs = Arc::new(Logs::in_memory());
            let dir = tempfile::tempdir().unwrap();
            let files = Folder::open(dir.path()).unwrap();
            let home = Home {
                chat: Arc::new(ChatService::new(logs, files, household.residents())),
                household,
                written: 0.into(),
                files: dir,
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

        // di did not make the group, and may still take bo out, not ana.
        let remove = |id: &str, member: &str| api::Remove {
            conversation: add.conversation.clone(),
            id: id.parse().unwrap(),
            members: vec![member.parse().unwrap()],
        };
        let ana = home
            .ask(device("di", "app"), REMOVE, &remove("r1", "ana"))
            .await;
        assert_eq!(code(ana), Code::NotKeeper);
        home.ask(device("di", "app"), REMOVE, &remove("r2", "bo"))
            .await
            .unwrap();
    }

    /// One end of a followed stream.
    struct Following {
        send: WriteHalf<DuplexStream>,
        recv: ReadHalf<DuplexStream>,
    }

    impl Home {
        /// `person` follows, over a pipe that holds `room` bytes.
        async fn follow(
            &self,
            caller: Caller,
            after: Option<Cursor>,
            room: usize,
        ) -> Result<Following, Fault> {
            let ours = self.open(caller, FOLLOW, &Follow { after }, room).await?;
            let (recv, send) = tokio::io::split(ours);
            Ok(Following { send, recv })
        }

        /// Opens a stream, over a pipe that holds `room` bytes.
        async fn open(
            &self,
            caller: Caller,
            method: &str,
            args: &impl serde::Serialize,
            room: usize,
        ) -> Result<DuplexStream, Fault> {
            let args = to_value(args).unwrap();
            let accepted = self.chat.clone().accept_open(caller, method.into(), args);
            let run = accepted.await.map_err(|e| match e {
                AppError::Failed(message) => Fault::parse(&message).expect(&message),
                other => panic!("not a fault of chat's: {other:?}"),
            })?;
            let (ours, theirs) = tokio::io::duplex(room);
            let (recv, send) = tokio::io::split(theirs);
            tokio::spawn(run(kuri_link::Duplex {
                send: Box::new(send),
                recv: Box::new(recv),
            }));
            Ok(ours)
        }

        /// ana sends `bytes`, said to be `size`.
        async fn upload(&self, to: &ConversationId, bytes: &[u8], size: u64) -> api::Uploaded {
            let ask = Upload {
                conversation: to.clone(),
                size,
            };
            let ana = device("ana", "app");
            let mut stream = self.open(ana, UPLOAD, &ask, ROOM).await.unwrap();
            // Refused halfway, it is not read to its end.
            let _ = stream.write_all(bytes).await;
            let _ = stream.shutdown().await;
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).await.unwrap();
            ciborium::from_reader(&answer[..]).unwrap()
        }

        async fn download(&self, caller: Caller, ask: &Download) -> Result<Vec<u8>, Fault> {
            let mut stream = self.open(caller, DOWNLOAD, ask, ROOM).await?;
            stream.shutdown().await.unwrap();
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).await.unwrap();
            Ok(bytes)
        }

        /// How many files are half there.
        fn unfinished(&self) -> usize {
            std::fs::read_dir(self.files.path().join("tmp"))
                .unwrap()
                .count()
        }

        /// ana's direct conversation with bo.
        async fn direct(&self) -> ConversationId {
            let made = self.ask(device("ana", "app"), DIRECT, &with("bo")).await;
            from_value::<api::ConversationView>(made.unwrap())
                .unwrap()
                .id
        }

        async fn say(&self, to: &ConversationId, id: &str) {
            let say = api::Say {
                conversation: to.clone(),
                id: id.parse().unwrap(),
                blocks: vec![kuri_dot_chat::Block::MentionAll {}],
                reply_to: None,
            };
            self.ask(device("ana", "app"), SAY, &say).await.unwrap();
        }
    }

    impl Following {
        /// The next event; none at a clean end.
        async fn next(&mut self) -> Option<Event> {
            let mut length = [0; 4];
            if let Err(e) = self.recv.read_exact(&mut length).await {
                assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
                return None;
            }
            let mut frame = vec![0; u32::from_be_bytes(length) as usize];
            self.recv.read_exact(&mut frame).await.unwrap();
            Some(ciborium::from_reader(&frame[..]).unwrap())
        }

        async fn ready(&mut self) -> Cursor {
            match self.next().await {
                Some(Event::Ready { cursor }) => cursor,
                other => panic!("not ready first: {other:?}"),
            }
        }

        /// The last message of the conversation it is told of next.
        async fn hears(&mut self) -> (String, Cursor) {
            match self.next().await {
                Some(Event::Conversation {
                    conversation,
                    cursor,
                }) => (conversation.last.unwrap().id.as_str().into(), cursor),
                other => panic!("not of a conversation: {other:?}"),
            }
        }

        async fn ends(&mut self) -> Code {
            let fault = match self.next().await {
                Some(Event::End { fault }) => Fault::parse(&fault).unwrap(),
                other => panic!("not the end: {other:?}"),
            };
            assert_eq!(self.next().await, None);
            fault.code
        }
    }

    const ROOM: usize = 1 << 16;

    // Time is tokio's own in these, and passes when nothing else happens.

    #[tokio::test(start_paused = true)]
    async fn a_follower_hears_what_happens_and_goes_on_where_it_ended() {
        let home = Home::new();
        let direct = home.direct().await;
        let bo = || device("bo", "page");
        let start = tokio::time::Instant::now();
        let mut stream = home.follow(bo(), None, ROOM).await.unwrap();
        stream.ready().await;
        home.say(&direct, "m1").await;
        assert_eq!(stream.hears().await.0, "m1");
        assert_eq!(start.elapsed(), Duration::ZERO, "at once");
        home.say(&direct, "m2").await;
        let (m2, cursor) = stream.hears().await;
        assert_eq!(m2, "m2");

        // Quiet, it still says that it is there; then its life is over.
        let mut beats = 0;
        while let Some(event) = stream.next().await {
            assert_eq!(event, Event::Heartbeat {});
            beats += 1;
        }
        assert_eq!(start.elapsed(), follow::LIFE);
        assert_eq!(beats, 2);

        home.say(&direct, "m3").await;
        home.say(&direct, "m4").await;
        let mut stream = home.follow(bo(), Some(cursor.clone()), ROOM).await.unwrap();
        assert_eq!(stream.ready().await, cursor);
        let (m4, cursor) = stream.hears().await;
        assert_eq!(m4, "m4", "both are told of once");
        home.say(&direct, "m5").await;
        assert_eq!(stream.hears().await.0, "m5");

        let mut late = home.follow(bo(), Some(cursor), ROOM).await.unwrap();
        late.ready().await;
        assert_eq!(late.hears().await.0, "m5");
    }

    #[tokio::test(start_paused = true)]
    async fn someone_removed_hears_no_more() {
        let home = Home::new();
        let group = api::Group {
            id: "g".parse().unwrap(),
            name: "g".into(),
            description: String::new(),
            members: vec!["bo".parse().unwrap()],
        };
        let made = home.ask(device("ana", "app"), GROUP, &group).await;
        let made: api::ConversationView = from_value(made.unwrap()).unwrap();
        let mut bo = home.follow(device("bo", "app"), None, ROOM).await.unwrap();
        bo.ready().await;
        home.change(Change::RemovePerson {
            person: "bo".parse().unwrap(),
        });
        home.say(&made.id, "m").await;
        assert_eq!(bo.ends().await, Code::NotMember);
        let refused = home.follow(device("bo", "app"), None, ROOM).await;
        assert_eq!(refused.err().unwrap().code, Code::NotMember);
    }

    #[tokio::test(start_paused = true)]
    async fn someone_removed_hears_not_even_that_it_is_quiet() {
        let home = Home::new();
        let mut quiet = home.follow(device("bo", "app"), None, ROOM).await.unwrap();
        quiet.ready().await;
        home.change(Change::RemovePerson {
            person: "bo".parse().unwrap(),
        });
        assert_eq!(quiet.ends().await, Code::NotMember);
    }

    #[tokio::test(start_paused = true)]
    async fn who_may_not_follow_is_refused_before_the_stream() {
        let home = Home::new();
        home.direct().await;
        let refused = home.follow(device("ana", "preview"), None, ROOM).await;
        assert_eq!(refused.err().unwrap().code, Code::NotMember);
        for (cursor, code) in [("x", Code::BadRequest), ("999", Code::ResumeExpired)] {
            let after = Some(Cursor(cursor.into()));
            let refused = home.follow(device("ana", "app"), after, ROOM).await;
            assert_eq!(refused.err().unwrap().code, code);
        }
        let other = home
            .chat
            .clone()
            .accept_open(device("ana", "app"), SAY.into(), Value::Null)
            .await;
        assert!(matches!(other, Err(AppError::NoSuchMethod(_))));
    }

    #[tokio::test(start_paused = true)]
    async fn one_stream_too_many_closes_the_oldest() {
        let home = Home::new();
        let ana = || device("ana", "app");
        let mut streams = Vec::new();
        for _ in 0..follow::MAX_OF_ONE {
            let mut stream = home.follow(ana(), None, ROOM).await.unwrap();
            stream.ready().await;
            streams.push(stream);
        }
        let mut bo = home.follow(device("bo", "app"), None, ROOM).await.unwrap();
        bo.ready().await;
        // One that closes itself gives its place up.
        let mut left = streams.remove(3);
        left.send.shutdown().await.unwrap();
        assert_eq!(left.next().await, None);
        streams.push(home.follow(ana(), None, ROOM).await.unwrap());
        streams.last_mut().unwrap().ready().await;

        home.follow(ana(), None, ROOM).await.unwrap().ready().await;
        assert_eq!(streams[0].ends().await, Code::TooManyStreams);
        assert_eq!(streams[1].next().await, Some(Event::Heartbeat {}));
        assert_eq!(bo.next().await, Some(Event::Heartbeat {}));
    }

    /// One who does not read holds no place past the stream's life.
    #[tokio::test(start_paused = true)]
    async fn a_stream_nobody_reads_is_given_up() {
        let home = Home::new();
        let direct = home.direct().await;
        let mut stuck = home.follow(device("bo", "app"), None, 64).await.unwrap();
        home.say(&direct, "m").await;
        tokio::time::sleep(follow::LIFE * 2).await;
        assert_eq!(home.chat.streams.count(), 0);
        let mut all = Vec::new();
        stuck.recv.read_to_end(&mut all).await.unwrap();
        assert!(all.len() < 200, "{}", all.len());
    }

    #[tokio::test]
    async fn a_minor_and_an_agent_do_not_reach_each_other() {
        let home = Home::new();
        let name = |s: &str| s.parse::<Name>().unwrap();
        home.change(Change::AddAgent {
            agent: name("helper"),
            acts_for: name("ana"),
        });
        home.change(Change::SetDisplay {
            name: name("bo"),
            display: Some("小博".parse().unwrap()),
        });
        let people = async |who: &str| -> People {
            let none = Value::Map(vec![]);
            let asked = home
                .chat
                .clone()
                .call(device(who, "page"), PEOPLE.into(), none);
            from_value(asked.await.unwrap()).unwrap()
        };
        let ana = OnePerson {
            dot: "ana".parse().unwrap(),
            display: None,
        };
        let bo = OnePerson {
            dot: "bo".parse().unwrap(),
            display: Some("小博".into()),
        };
        let helper = OneAgent {
            dot: "helper".parse().unwrap(),
            display: None,
            acts_for: "ana".parse().unwrap(),
        };
        let mut seen = People {
            me: ana.clone(),
            people: vec![bo.clone()],
            agents: vec![helper.clone()],
        };
        assert_eq!(people("ana").await, seen);
        (seen.me, seen.people, seen.agents) = (bo, vec![ana], vec![]);
        assert_eq!(people("bo").await, seen);

        // An adult reaches it; a minor does not, nor in a group of others',
        // and no change to the household says otherwise.
        let direct = async |who: &str| home.ask(device(who, "app"), DIRECT, &with("helper")).await;
        direct("ana").await.unwrap();
        assert_eq!(code(direct("bo").await), Code::Unreachable);
        let group = |id: &str| api::Group {
            id: id.parse().unwrap(),
            name: "g".into(),
            description: String::new(),
            members: vec!["bo".parse().unwrap(), "helper".parse().unwrap()],
        };
        let both = home.ask(device("ana", "app"), GROUP, &group("g1")).await;
        assert_eq!(code(both), Code::Unreachable);

        // Grown up he does, and what was begun then ends if he is said to be
        // a minor again.
        let minor = |minor| Change::SetMinor {
            person: name("bo"),
            minor,
        };
        home.change(minor(false));
        seen.agents = vec![helper];
        assert_eq!(people("bo").await, seen);
        let group = home.ask(device("ana", "app"), GROUP, &group("g2")).await;
        let group: api::ConversationView = from_value(group.unwrap()).unwrap();
        let made: api::ConversationView = from_value(direct("bo").await.unwrap()).unwrap();
        let say = |id: &str| api::Say {
            conversation: made.id.clone(),
            id: id.parse().unwrap(),
            blocks: vec![kuri_dot_chat::Block::MentionAll {}],
            reply_to: None,
        };
        home.ask(device("bo", "app"), SAY, &say("m1"))
            .await
            .unwrap();
        let group = |id: &str| api::Say {
            conversation: group.id.clone(),
            ..say(id)
        };
        home.ask(device("bo", "app"), SAY, &group("m1"))
            .await
            .unwrap();
        home.change(minor(true));
        for say in [say("m2"), group("m2")] {
            let more = home.ask(device("bo", "app"), SAY, &say).await;
            assert_eq!(code(more), Code::Unreachable);
        }
        // In the group the agent is kept from its words to him as well, and
        // an adult is not.
        let more = home.ask(agent("helper", "ana"), SAY, &group("m3")).await;
        assert_eq!(code(more), Code::Unreachable);
        home.ask(device("ana", "app"), SAY, &group("m4"))
            .await
            .unwrap();

        // Claims that name an agent as a person are no person's.
        let posing = home
            .ask(device("helper", "app"), LIST, &api::List::default())
            .await;
        assert_eq!(code(posing), Code::NotMember);
        home.change(Change::RemoveAgent {
            agent: name("helper"),
        });
        // What was said to it is there to read, and that is all.
        let made: api::ConversationView = from_value(direct("ana").await.unwrap()).unwrap();
        let say = api::Say {
            conversation: made.id,
            ..say("m3")
        };
        let more = home.ask(device("ana", "app"), SAY, &say).await;
        assert_eq!(code(more), Code::Unreachable);
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_talks_as_itself() {
        let home = Home::new();
        let name = |s: &str| s.parse::<Name>().unwrap();
        let dot = |s: &str| s.parse::<Dot>().unwrap();
        for (agent, of) in [("helper", "ana"), ("other", "ana")] {
            home.change(Change::AddAgent {
                agent: name(agent),
                acts_for: name(of),
            });
        }
        let helper = || agent("helper", "ana");
        let none = Value::Map(vec![]);
        let asked = home.chat.clone().call(helper(), PEOPLE.into(), none).await;
        let seen: People = from_value(asked.unwrap()).unwrap();
        // Not bo, who is a minor.
        let people: Vec<Dot> = seen.people.into_iter().map(|p| p.dot).collect();
        let agents: Vec<Dot> = seen.agents.into_iter().map(|a| a.dot).collect();
        assert_eq!(seen.me.dot, dot("helper"));
        assert_eq!((people, agents), (vec![dot("ana")], vec![dot("other")]));
        let bo = home.ask(helper(), DIRECT, &with("bo")).await;
        assert_eq!(code(bo), Code::Unreachable);

        let made = home.ask(helper(), DIRECT, &with("ana")).await;
        let made: api::ConversationView = from_value(made.unwrap()).unwrap();
        let mut stream = home.follow(helper(), None, ROOM).await.unwrap();
        stream.ready().await;
        home.say(&made.id, "m1").await;
        assert_eq!(stream.hears().await.0, "m1");
        let say = api::Say {
            conversation: made.id.clone(),
            id: "m2".parse().unwrap(),
            blocks: vec![kuri_dot_chat::Block::MentionAll {}],
            reply_to: Some("m1".parse().unwrap()),
        };
        let said = home.ask(helper(), SAY, &say).await.unwrap();
        let said: api::MessageView = from_value(said).unwrap();
        assert_eq!(said.by, dot("helper"));
        let between = home.ask(helper(), DIRECT, &with("other")).await;
        between.unwrap();
        // What ana and bo say to one another is not its to read, though it
        // is ana's.
        let conversation = home.direct().await;
        let get = home.ask(helper(), GET, &api::Get { conversation }).await;
        assert_eq!(code(get), Code::NotFound);

        // Only as the household has it, and as nothing else.
        let list = api::List::default();
        for refused in [
            agent("helper", "bo"),
            agent("nobody", "ana"),
            agent("ana", "ana"),
            agent("bo", "ana"),
            caller(vec![("agent", text("helper")), ("role", text("agent"))]),
            caller(vec![
                ("agent", text("helper")),
                ("for", text("ana")),
                ("role", text("app")),
            ]),
            caller(vec![
                ("agent", text("helper")),
                ("for", text("ana")),
                ("person", text("ana")),
                ("household", Value::Bool(true)),
                ("role", text("agent")),
            ]),
        ] {
            let answer = home.ask(refused.clone(), LIST, &list).await;
            assert_eq!(code(answer), Code::NotMember, "{refused:?}");
        }
        home.change(Change::RemoveAgent {
            agent: name("helper"),
        });
        let answer = home.ask(helper(), LIST, &list).await;
        assert_eq!(code(answer), Code::NotMember);
        while let Some(event) = stream.next().await {
            if let Event::End { fault } = event {
                assert_eq!(Fault::parse(&fault).unwrap().code, Code::NotMember);
                return;
            }
        }
        panic!("the agent's stream did not end with it");
    }

    impl Home {
        fn adult(&self, person: &str) {
            self.change(Change::AddPerson {
                person: person.parse().unwrap(),
                minor: false,
                owner: false,
            });
        }

        fn runs(&self, service: &str) {
            let service = service.parse().unwrap();
            self.change(Change::AddService { service });
        }

        fn grant(&self, person: &str) {
            self.change(Change::Grant {
                person: person.parse().unwrap(),
                service: APP.parse().unwrap(),
            });
        }

        fn revoke(&self, person: &str) {
            self.change(Change::Revoke {
                person: person.parse().unwrap(),
                service: APP.parse().unwrap(),
            });
        }

        /// ana's group with `members`.
        async fn group(&self, members: &[&str]) -> ConversationId {
            let group = api::Group {
                id: "g".parse().unwrap(),
                name: "g".into(),
                description: String::new(),
                members: members.iter().map(|m| m.parse().unwrap()).collect(),
            };
            let made = self.ask(device("ana", "app"), GROUP, &group).await;
            from_value::<api::ConversationView>(made.unwrap())
                .unwrap()
                .id
        }

        async fn add(&self, to: &ConversationId, id: &str, member: &str) {
            let add = api::Add {
                conversation: to.clone(),
                id: id.parse().unwrap(),
                members: vec![member.parse().unwrap()],
            };
            self.ask(device("ana", "app"), ADD, &add).await.unwrap();
        }

        /// Who is in ana's conversation, by name.
        async fn members(&self, conversation: &ConversationId) -> Vec<String> {
            let conversation = conversation.clone();
            let get = api::Get { conversation };
            let got = self.ask(device("ana", "app"), GET, &get).await.unwrap();
            let got: api::ConversationView = from_value(got).unwrap();
            let names = got.members.iter().map(|dot| dot.as_str().to_owned());
            names.collect()
        }

        /// Whom ana may reach, people and agents, by name.
        async fn reached(&self) -> Vec<String> {
            let none = Value::Map(vec![]);
            let asked = self
                .chat
                .clone()
                .call(device("ana", "app"), PEOPLE.into(), none);
            let seen: People = from_value(asked.await.unwrap()).unwrap();
            let people = seen.people.into_iter().map(|p| p.dot);
            let both = people.chain(seen.agents.into_iter().map(|a| a.dot));
            both.map(|dot| dot.as_str().to_owned()).collect()
        }

        async fn forget(&self, person: &str, number: u64) -> Result<Value, AppError> {
            let setup = caller(vec![("service", text("setup")), ("role", text("service"))]);
            let person = person.parse().unwrap();
            self.ask(setup, FORGET, &Forget { person, number }).await
        }
    }

    #[tokio::test]
    async fn chat_is_for_those_who_were_given_it() {
        let home = Home::new();
        let list = api::List::default();
        home.adult("cy");
        home.change(Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "cy".parse().unwrap(),
        });
        let direct = home.direct().await;
        assert_eq!(home.reached().await, ["bo", "cy", "helper"]);

        // The home runs services, and chat is none of them: nobody's.
        home.runs("library");
        let ana = home.ask(device("ana", "app"), LIST, &list).await;
        assert_eq!(code(ana), Code::NotMember);

        // An owner has it, and those who were given it with their agents.
        home.runs("chat");
        assert!(home.reached().await.is_empty());
        for asker in [
            device("bo", "app"),
            device("cy", "page"),
            agent("helper", "cy"),
        ] {
            let refused = home.ask(asker, LIST, &list).await;
            assert_eq!(code(refused), Code::NotMember);
        }
        // The conversation with bo is there, and nothing is said in it.
        for other in ["cy", "helper"] {
            let refused = home.ask(device("ana", "app"), DIRECT, &with(other)).await;
            assert_eq!(code(refused), Code::Unreachable, "{other}");
        }
        let say = api::Say {
            conversation: direct,
            id: "m".parse().unwrap(),
            blocks: vec![kuri_dot_chat::Block::MentionAll {}],
            reply_to: None,
        };
        let refused = home.ask(device("ana", "app"), SAY, &say).await;
        assert_eq!(code(refused), Code::Unreachable);

        home.grant("cy");
        assert_eq!(home.reached().await, ["cy", "helper"]);
        home.ask(agent("helper", "cy"), LIST, &list).await.unwrap();
        home.grant("bo");
        home.ask(device("ana", "app"), SAY, &say).await.unwrap();
    }

    #[tokio::test]
    async fn setup_has_someone_forgotten_if_they_have_no_chat() {
        let home = Home::new();
        for person in ["cy", "di"] {
            home.adult(person);
        }
        home.change(Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "cy".parse().unwrap(),
        });
        let group = home.group(&["cy", "di", "helper"]).await;
        // di is about to be given chat, and is not taken for gone.
        home.runs("chat");
        home.grant("cy");
        home.revoke("cy");
        assert_eq!(home.members(&group).await, ["ana", "cy", "di", "helper"]);
        home.forget("cy", 7).await.unwrap();
        assert_eq!(home.members(&group).await, ["ana", "di"]);

        // Given it back and added, they stay whenever it is asked: again, or
        // for the first time and late, for a change before that.
        home.grant("cy");
        home.add(&group, "a1", "cy").await;
        for number in [7, 8] {
            home.forget("cy", number).await.unwrap();
        }
        assert_eq!(home.members(&group).await, ["ana", "cy", "di"]);
        // It is taken again, and whichever change is named they go.
        home.revoke("cy");
        home.forget("cy", 7).await.unwrap();
        assert_eq!(home.members(&group).await, ["ana", "di"]);
    }

    #[tokio::test]
    async fn a_home_that_removes_its_last_service_has_no_chat() {
        let home = Home::new();
        let group = home.group(&["bo"]).await;
        home.runs("chat");
        home.grant("bo");
        home.change(Change::RemoveService {
            service: "chat".parse().unwrap(),
        });
        for asker in ["ana", "bo"] {
            let list = api::List::default();
            let refused = home.ask(device(asker, "app"), LIST, &list).await;
            assert_eq!(code(refused), Code::NotMember, "{asker}");
        }
        home.forget("bo", 1).await.unwrap();
        // ana has it again, to look who is there.
        home.runs("chat");
        assert_eq!(home.members(&group).await, ["ana"]);
    }

    #[tokio::test]
    async fn someone_removed_is_forgotten_with_their_agents() {
        let home = Home::new();
        home.adult("cy");
        home.change(Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "cy".parse().unwrap(),
        });
        let group = home.group(&["cy", "helper"]).await;
        home.change(Change::RemovePerson {
            person: "cy".parse().unwrap(),
        });
        home.forget("cy", 5).await.unwrap();
        assert_eq!(home.members(&group).await, ["ana"]);
        // Someone there never was is forgotten as well.
        home.forget("nobody", 6).await.unwrap();
    }

    #[tokio::test]
    async fn only_setup_has_someone_forgotten() {
        let home = Home::new();
        let group = home.group(&["bo"]).await;
        // Chat is ana's alone from here on.
        home.runs("chat");
        let forget = Forget {
            person: "bo".parse().unwrap(),
            number: 1,
        };
        for refused in [
            device("ana", "app"),
            device("ana", "setup"),
            agent("setup", "ana"),
            caller(vec![
                ("service", text("library")),
                ("role", text("service")),
            ]),
            caller(vec![
                ("service", text("setup")),
                ("person", text("ana")),
                ("role", text("app")),
            ]),
        ] {
            let answer = home.ask(refused.clone(), FORGET, &forget).await;
            assert!(answer.is_err(), "{refused:?}");
        }
        assert_eq!(home.members(&group).await, ["ana", "bo"]);
        home.forget("bo", 1).await.unwrap();
        assert_eq!(home.members(&group).await, ["ana"]);
    }

    #[tokio::test(start_paused = true)]
    async fn whoever_is_forgotten_hears_no_more_at_once() {
        let home = Home::new();
        home.runs("chat");
        home.grant("bo");
        let mut bo = home.follow(device("bo", "app"), None, ROOM).await.unwrap();
        let mut ana = home.follow(device("ana", "app"), None, ROOM).await.unwrap();
        bo.ready().await;
        ana.ready().await;
        let start = tokio::time::Instant::now();
        home.revoke("bo");
        home.forget("bo", 4).await.unwrap();
        assert_eq!(bo.ends().await, Code::NotMember);
        assert_eq!(start.elapsed(), Duration::ZERO);
        // The others go on.
        assert_eq!(ana.next().await, Some(Event::Heartbeat {}));
        assert_eq!(start.elapsed(), follow::HEARTBEAT);
    }

    /// A helper is paired as an agent, and is no one here.
    #[tokio::test]
    async fn a_helper_has_no_place_in_chat() {
        let home = Home::new();
        let ticket = "T1".parse().unwrap();
        home.change(Change::IssueTicket {
            ticket,
            person: "ana".parse().unwrap(),
            role: crate::household::Role::Agent,
            agent: Some("tinker".parse().unwrap()),
            expires: 600,
        });
        home.change(Change::PairDevice {
            device: NodeKey::from_bytes(&[7; 32]).public().into(),
            ticket: "T1".parse().unwrap(),
        });
        let list = api::List::default();
        let refused = home.ask(agent("tinker", "ana"), LIST, &list).await;
        assert_eq!(code(refused), Code::NotMember);
        assert_eq!(home.reached().await, ["bo"]);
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
        let all: Vec<&str> = METHODS.into_iter().chain([FORGET]).collect();
        assert_eq!(home.chat.method_names(), all);
    }

    /// A message of ana's that is one file.
    fn a_file(to: &ConversationId, id: &str, kept: &api::Uploaded) -> api::Say {
        let api::Uploaded::Kept { file, size } = kept else {
            panic!("not kept: {kept:?}")
        };
        api::Say {
            conversation: to.clone(),
            id: id.parse().unwrap(),
            blocks: vec![kuri_dot_chat::Block::File {
                file: file.clone(),
                size: *size,
                name: "a.bin".into(),
                media: "application/octet-stream".into(),
                picture: None,
            }],
            reply_to: None,
        }
    }

    fn why(refused: api::Uploaded) -> String {
        match refused {
            api::Uploaded::Refused { error } => error.code,
            kept => panic!("kept: {kept:?}"),
        }
    }

    #[tokio::test]
    async fn a_file_is_sent_said_and_fetched() {
        let home = Home::new();
        let direct = home.direct().await;
        // More than is read or written at a time.
        let bytes: Vec<u8> = (0..700_001_u32).map(|n| (n / 7) as u8).collect();
        let kept = home.upload(&direct, &bytes, 700_001).await;
        assert_eq!(home.upload(&direct, &bytes, 700_001).await, kept);
        let say = a_file(&direct, "m", &kept);
        let ana = device("ana", "app");
        let mut ask = Download {
            conversation: direct.clone(),
            message: say.id.clone(),
            file: match &kept {
                api::Uploaded::Kept { file, .. } => file.clone(),
                refused => panic!("{refused:?}"),
            },
            offset: 0,
        };
        let early = home.download(ana.clone(), &ask).await.unwrap_err();
        assert_eq!(early.code, Code::NotFound, "nobody has said it");
        home.ask(ana, SAY, &say).await.unwrap();

        let bo = || device("bo", "page");
        assert!(home.download(bo(), &ask).await.unwrap() == bytes);
        ask.offset = 600_000;
        assert!(home.download(bo(), &ask).await.unwrap() == bytes[600_000..]);
        ask.offset = 700_001;
        assert!(home.download(bo(), &ask).await.unwrap().is_empty());
        ask.offset += 1;
        let past = home.download(bo(), &ask).await.unwrap_err();
        assert_eq!(past.code, Code::BadRequest);
        ask.offset = 0;
        let preview = home.download(device("ana", "preview"), &ask).await;
        assert_eq!(preview.unwrap_err().code, Code::NotMember);

        std::fs::remove_dir_all(home.files.path().join(direct.as_str())).unwrap();
        let lost = home.download(bo(), &ask).await.unwrap_err();
        assert_eq!(lost.code, Code::NoFile);
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_that_does_not_come_whole_is_not_kept() {
        let home = Home::new();
        let direct = home.direct().await;
        for (bytes, size) in [(&b"abc"[..], 4), (b"abc", 2), (b"", 1), (b"a", 0)] {
            let refused = home.upload(&direct, bytes, size).await;
            assert_eq!(why(refused), "bad_request", "{size}");
            assert_eq!(home.unfinished(), 0);
        }
        let empty = home.upload(&direct, b"", 0).await;
        assert!(matches!(empty, api::Uploaded::Kept { size: 0, .. }));

        // One that stops coming is given up, and its place with it.
        let ask = Upload {
            conversation: direct.clone(),
            size: 9,
        };
        let ana = || device("ana", "app");
        let mut stopped = Vec::new();
        for _ in 0..transfer::MAX_OF_ONE {
            let mut stream = home.open(ana(), UPLOAD, &ask, ROOM).await.unwrap();
            stream.write_all(b"abc").await.unwrap();
            stopped.push(stream);
        }
        let refused = home.open(ana(), UPLOAD, &ask, ROOM).await.unwrap_err();
        assert_eq!(refused.code, Code::TooManyStreams);
        for stream in &mut stopped {
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).await.unwrap();
            assert_eq!(
                why(ciborium::from_reader(&answer[..]).unwrap()),
                "bad_request"
            );
        }
        assert_eq!(home.unfinished(), 0);
        home.open(ana(), UPLOAD, &ask, ROOM).await.unwrap();

        let too_large = Upload {
            conversation: direct,
            size: kuri_dot_chat::blocks::MAX_FILE + 1,
        };
        let refused = home.open(ana(), UPLOAD, &too_large, ROOM).await;
        assert_eq!(refused.unwrap_err().code, Code::TooLarge);
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_nobody_takes_is_not_waited_for() {
        let home = Home::new();
        let direct = home.direct().await;
        let kept = home.upload(&direct, &[7; 100_000], 100_000).await;
        let say = a_file(&direct, "m", &kept);
        home.ask(device("ana", "app"), SAY, &say).await.unwrap();
        let api::Uploaded::Kept { file, .. } = kept else {
            unreachable!()
        };
        let ask = Download {
            conversation: direct,
            message: say.id,
            file,
            offset: 0,
        };
        let bo = || device("bo", "app");
        let mut streams = Vec::new();
        for _ in 0..transfer::MAX_OF_ONE {
            streams.push(home.open(bo(), DOWNLOAD, &ask, 10).await.unwrap());
        }
        let refused = home.open(bo(), DOWNLOAD, &ask, 10).await.unwrap_err();
        assert_eq!(refused.code, Code::TooManyStreams);
        tokio::time::sleep(transfer::STALL * 2).await;
        home.open(bo(), DOWNLOAD, &ask, 10).await.unwrap();
        // Cut off, it is short, and may not look it.
        let mut some = Vec::new();
        streams[0].read_to_end(&mut some).await.unwrap();
        assert!(some.len() < 100_000);
    }
}
