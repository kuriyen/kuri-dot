//! Chat over a store, as a host asks it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kuri_dot_chat::api::{
    Add, Changed, Changes, ConversationView, Cursor, Direct, Download, Edit, Event, Get, Group,
    Kind, List, MessageView, Messages, React, Read, Recall, Remove, Say, Upload,
};
use kuri_dot_chat::blocks::{Bytes, MAX_FILE, Picture};
use kuri_dot_chat::chat::{Apart, MAX_ANSWER, MAX_NAMED, MAX_PAGE, conversation_of};
use kuri_dot_chat::files;
use kuri_dot_chat::store::{self, Answer, Change, Memory, Row, Store, StoreError};
use kuri_dot_chat::{Block, Chat, Code, ConversationId, Directory, Dot, Fault, MessageId};

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> MessageId {
    s.parse().unwrap()
}

fn text(s: &str) -> Vec<Block> {
    vec![Block::Text { text: s.into() }]
}

/// Everyone may talk to everyone, but for the pairs in it, and is there, but
/// for those gone.
#[derive(Default)]
struct Apartness(Mutex<Vec<(Dot, Dot)>>, Mutex<Vec<Dot>>);

impl Apartness {
    fn part(&self, a: &str, b: &str) {
        self.0.lock().unwrap().push((dot(a), dot(b)));
    }
}

impl Directory for Apartness {
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
        Box::pin(async move {
            let all: Vec<&Dot> = there.iter().chain(new).collect();
            for (n, dot) in all.iter().enumerate() {
                assert!(!all[..n].contains(dot), "{dot} is named twice");
            }
            let pairs = self.0.lock().unwrap();
            Ok(pairs
                .iter()
                .find(|(a, b)| {
                    all.contains(&a) && all.contains(&b) && (new.contains(a) || new.contains(b))
                })
                .cloned())
        })
    }

    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        Box::pin(async move {
            let gone = self.1.lock().unwrap();
            Ok(dots.iter().filter(|d| gone.contains(d)).cloned().collect())
        })
    }
}

struct Home {
    store: Arc<dyn Store>,
    files: Arc<files::Memory>,
    directory: Arc<Apartness>,
    clock: Arc<AtomicU64>,
    chat: Chat,
}

impl Home {
    fn new() -> Home {
        Home::over(Arc::new(Memory::default()))
    }

    fn over(store: Arc<dyn Store>) -> Home {
        let directory = Arc::new(Apartness::default());
        let clock = Arc::new(AtomicU64::new(1));
        let files = Arc::new(files::Memory::default());
        Home {
            chat: chat(&store, &files, &directory, &clock),
            store,
            files,
            directory,
            clock,
        }
    }

    /// Another server over the same store, as after a restart or beside it.
    fn another(&self) -> Chat {
        chat(&self.store, &self.files, &self.directory, &self.clock)
    }

    async fn group(&self, by: &str, members: &[&str]) -> ConversationId {
        self.chat
            .group(&dot(by), group("g", members))
            .await
            .unwrap()
            .id
    }

    async fn say(&self, to: &ConversationId, by: &str, name: &str) -> MessageView {
        self.chat.say(&dot(by), say(to, name, name)).await.unwrap()
    }

    async fn get(&self, by: &str, conversation: &ConversationId) -> ConversationView {
        let conversation = conversation.clone();
        self.chat.get(&dot(by), Get { conversation }).await.unwrap()
    }
}

fn chat(
    store: &Arc<dyn Store>,
    files: &Arc<files::Memory>,
    directory: &Arc<Apartness>,
    clock: &Arc<AtomicU64>,
) -> Chat {
    let clock = clock.clone();
    let clock = move || clock.fetch_add(1, Ordering::SeqCst);
    Chat::new(store.clone(), files.clone(), directory.clone(), clock)
}

fn group(name: &str, members: &[&str]) -> Group {
    Group {
        id: id(name),
        name: name.into(),
        description: String::new(),
        members: members.iter().map(|m| dot(m)).collect(),
    }
}

fn say(to: &ConversationId, name: &str, words: &str) -> Say {
    Say {
        conversation: to.clone(),
        id: id(name),
        blocks: text(words),
        reply_to: None,
    }
}

fn edit(to: &ConversationId, name: &str, message: &str, words: &str) -> Edit {
    Edit {
        conversation: to.clone(),
        id: id(name),
        message: id(message),
        blocks: text(words),
    }
}

fn recall(to: &ConversationId, name: &str, message: &str) -> Recall {
    Recall {
        conversation: to.clone(),
        id: id(name),
        message: id(message),
    }
}

fn messages(of: &ConversationId) -> Messages {
    Messages {
        conversation: of.clone(),
        thread: None,
        before: None,
        after: None,
        limit: None,
    }
}

fn names(messages: &[MessageView]) -> Vec<&str> {
    messages.iter().map(|m| m.id.as_str()).collect()
}

fn code<T: std::fmt::Debug>(answer: Result<T, Fault>) -> Code {
    answer.unwrap_err().code
}

#[tokio::test]
async fn the_memory_store_does_what_a_store_must() {
    store::check(&Memory::default()).await;
}

#[tokio::test]
async fn two_dots_have_one_direct_conversation() {
    let home = Home::new();
    let with = |s: &str| Direct { with: dot(s) };
    let one = home.chat.direct(&dot("ana"), with("bo")).await.unwrap();
    let same = home.chat.direct(&dot("bo"), with("ana")).await.unwrap();
    assert_eq!(one, same);
    assert_eq!(one.kind, Kind::Direct);
    assert_eq!(one.members, [dot("ana"), dot("bo")]);

    let said = home.say(&one.id, "ana", "hi").await;
    assert_eq!((said.by, said.blocks), (dot("ana"), text("hi")));
    assert_eq!(home.get("bo", &one.id).await.unread, 1);
    assert_eq!(home.get("ana", &one.id).await.unread, 0);

    let own = home.chat.direct(&dot("ana"), with("ana")).await.unwrap();
    home.say(&own.id, "ana", "note").await;
    assert_eq!(own.members, [dot("ana")]);
}

#[tokio::test]
async fn a_retry_is_written_once_and_answers_as_things_are_now() {
    let home = Home::new();
    let (ana, bo) = (dot("ana"), dot("bo"));
    let g = home.group("ana", &["bo"]).await;
    assert_eq!(home.group("ana", &["bo", "bo", "bo"]).await, g);
    assert_eq!(
        code(home.chat.group(&ana, group("g", &["cy"])).await),
        Code::Conflict
    );

    let first = home.chat.say(&ana, say(&g, "m", "hi")).await.unwrap();
    assert_eq!(
        home.chat.say(&ana, say(&g, "m", "hi")).await.unwrap(),
        first
    );
    // The same id for other words, or by another.
    assert_eq!(
        code(home.chat.say(&ana, say(&g, "m", "ho")).await),
        Code::Conflict
    );
    assert_eq!(
        code(home.chat.say(&bo, say(&g, "m", "hi")).await),
        Code::Conflict
    );
    let page = home.chat.messages(&bo, messages(&g)).await.unwrap();
    assert_eq!(page.messages, [first]);

    home.chat
        .edit(&ana, edit(&g, "e", "m", "hey"))
        .await
        .unwrap();
    home.chat.recall(&ana, recall(&g, "r", "m")).await.unwrap();
    // Each of the three sent again, now that the message is recalled.
    for again in [
        home.chat.say(&ana, say(&g, "m", "hi")).await,
        home.chat.edit(&ana, edit(&g, "e", "m", "hey")).await,
        home.chat.recall(&ana, recall(&g, "r", "m")).await,
    ] {
        let message = again.unwrap();
        assert!(message.recalled && message.blocks.is_empty());
        assert_eq!(message.edits, 1);
    }
    // One new, on a message recalled, is refused.
    assert_eq!(
        code(home.chat.recall(&ana, recall(&g, "r2", "m")).await),
        Code::Recalled
    );
}

#[tokio::test]
async fn an_edit_shows_the_new_words_in_the_old_place() {
    let home = Home::new();
    let g = home.group("ana", &["bo"]).await;
    let said = home.say(&g, "ana", "m1").await;
    home.say(&g, "bo", "m2").await;
    let edited = home
        .chat
        .edit(&dot("ana"), edit(&g, "e", "m1", "better"))
        .await
        .unwrap();
    assert_eq!(edited.blocks, text("better"));
    assert_eq!((edited.at, edited.edits), (said.at, 1));
    assert!(edited.edited_at.unwrap() > said.at);
    let page = home.chat.messages(&dot("bo"), messages(&g)).await.unwrap();
    assert_eq!(names(&page.messages), ["m1", "m2"]);
    assert_eq!(page.messages[0], edited);
}

#[tokio::test]
async fn to_anyone_outside_a_conversation_is_not_there() {
    let home = Home::new();
    let g = home.group("ana", &["bo"]).await;
    home.say(&g, "ana", "m").await;
    let nowhere = ConversationId::group(&dot("ana"), &id("never"));
    let cy = dot("cy");
    let mut told = Vec::new();
    for at in [&g, &nowhere] {
        let conversation = at.clone();
        let read = Read {
            conversation: at.clone(),
            message: id("m"),
        };
        let add = Add {
            conversation: at.clone(),
            id: id("a"),
            members: vec![cy.clone()],
        };
        told.push([
            home.chat.get(&cy, Get { conversation }).await.unwrap_err(),
            home.chat.messages(&cy, messages(at)).await.unwrap_err(),
            // The id is taken in the one, and that must not show either.
            home.chat.say(&cy, say(at, "m", "x")).await.unwrap_err(),
            home.chat
                .edit(&cy, edit(at, "e", "m", "x"))
                .await
                .unwrap_err(),
            home.chat
                .recall(&cy, recall(at, "r", "m"))
                .await
                .unwrap_err(),
            home.chat.read(&cy, read).await.unwrap_err(),
            home.chat.add(&cy, add).await.unwrap_err(),
        ]);
    }
    assert_eq!(told[0], told[1], "word for word the same");
    assert!(told[0].iter().all(|fault| fault.code == Code::NotFound));
    let listed = home.chat.list(&cy, List::default()).await.unwrap();
    assert!(listed.conversations.is_empty());
}

#[tokio::test]
async fn those_kept_apart_are_in_no_conversation_together() {
    let home = Home::new();
    let (ana, kid) = (dot("ana"), dot("kid"));
    home.directory.part("kid", "bot");
    let with = Direct { with: dot("bot") };
    assert_eq!(code(home.chat.direct(&kid, with).await), Code::Unreachable);
    assert_eq!(
        code(home.chat.group(&ana, group("x", &["kid", "bot"])).await),
        Code::Unreachable
    );
    let g = home.group("ana", &["kid"]).await;
    let add = |name: &str, who: &[&str]| Add {
        conversation: g.clone(),
        id: id(name),
        members: who.iter().map(|m| dot(m)).collect(),
    };
    assert_eq!(
        code(home.chat.add(&ana, add("a1", &["bot"])).await),
        Code::Unreachable
    );
    assert_eq!(home.get("ana", &g).await.members.len(), 2);

    // Parted later: what was said stays, a word more is refused, an edit
    // included, and taking one's words back is not.
    let d = home
        .chat
        .direct(&ana, Direct { with: dot("bo") })
        .await
        .unwrap()
        .id;
    home.say(&d, "ana", "m").await;
    home.directory.part("ana", "bo");
    assert_eq!(
        code(home.chat.say(&ana, say(&d, "n", "x")).await),
        Code::Unreachable
    );
    assert_eq!(
        code(home.chat.edit(&ana, edit(&d, "e", "m", "x")).await),
        Code::Unreachable
    );
    home.chat.say(&ana, say(&d, "m", "m")).await.unwrap();
    home.chat.recall(&ana, recall(&d, "r", "m")).await.unwrap();
}

#[tokio::test]
async fn in_a_group_only_those_kept_apart_fall_silent() {
    let home = Home::new();
    let (kid, bot, ana) = (dot("kid"), dot("bot"), dot("ana"));
    let g = home.group("ana", &["kid", "bot"]).await;
    home.say(&g, "kid", "m").await;
    home.say(&g, "ana", "n").await;
    home.directory.part("kid", "bot");
    for (by, name) in [(&kid, "k"), (&bot, "b")] {
        let said = home.chat.say(by, say(&g, name, "x")).await;
        assert_eq!(code(said), Code::Unreachable);
        let on = home
            .chat
            .react(
                by,
                React {
                    conversation: g.clone(),
                    id: id(&format!("{name}r")),
                    message: id("n"),
                    emoji: "👍".into(),
                    on: true,
                },
            )
            .await;
        assert_eq!(code(on), Code::Unreachable);
    }
    let edited = home.chat.edit(&kid, edit(&g, "e", "m", "x")).await;
    assert_eq!(code(edited), Code::Unreachable);
    // The others go on, and the two read, take back and leave.
    home.say(&g, "ana", "o").await;
    let page = home.chat.messages(&kid, messages(&g)).await.unwrap();
    assert_eq!(names(&page.messages), ["m", "n", "o"]);
    home.chat.recall(&kid, recall(&g, "r", "m")).await.unwrap();
    let leave = Remove {
        conversation: g.clone(),
        id: id("out"),
        members: vec![bot.clone()],
    };
    home.chat.remove(&ana, leave).await.unwrap();
    home.say(&g, "kid", "p").await;
}

/// Two that may not be together are brought in at once by two servers, each
/// of which sees only the one it brings.
#[tokio::test]
async fn those_brought_together_by_a_race_say_nothing() {
    let store = Arc::new(Overtaken {
        inner: Memory::default(),
        first: Mutex::default(),
    });
    let home = Home::over(store.clone());
    home.directory.part("kid", "bot");
    let g = home.group("ana", &[]).await;
    *store.first.lock().unwrap() = Some((
        format!("talk/{g}"),
        "a".into(),
        r#"{"id":"a","by":"ana","at":9,"fact":{"fact":"added","members":["kid"]}}"#.into(),
    ));
    let add = Add {
        conversation: g.clone(),
        id: id("b"),
        members: vec![dot("bot")],
    };
    let both = home.chat.add(&dot("ana"), add).await.unwrap();
    assert_eq!(both.members.len(), 3);
    for (by, name) in [("kid", "k"), ("bot", "l")] {
        let said = home.chat.say(&dot(by), say(&g, name, "x")).await;
        assert_eq!(code(said), Code::Unreachable);
    }
    home.say(&g, "ana", "m").await;
}

#[tokio::test]
async fn adding_those_there_already_writes_nothing() {
    let home = Home::new();
    let g = home.group("ana", &["bo"]).await;
    let before = home.store.changes(0, 9).await.unwrap();
    let add = |name: &str, who: &[&str]| Add {
        conversation: g.clone(),
        id: id(name),
        members: who.iter().map(|m| dot(m)).collect(),
    };
    home.chat
        .add(&dot("ana"), add("a1", &["bo"]))
        .await
        .unwrap();
    assert_eq!(home.store.changes(0, 9).await.unwrap(), before);
    let view = home
        .chat
        .add(&dot("bo"), add("a2", &["cy", "bo", "cy"]))
        .await
        .unwrap();
    assert_eq!(view.members, [dot("ana"), dot("bo"), dot("cy")]);
    let listed = home.chat.list(&dot("cy"), List::default()).await.unwrap();
    assert_eq!(listed.conversations.len(), 1);
}

#[tokio::test]
async fn reading_goes_forward_and_is_known_after_a_restart() {
    let home = Home::new();
    let bo = dot("bo");
    let g = home.group("ana", &["bo"]).await;
    for name in ["m1", "m2", "m3"] {
        home.say(&g, "ana", name).await;
    }
    let read = |name: &str| Read {
        conversation: g.clone(),
        message: id(name),
    };
    assert_eq!(home.chat.read(&bo, read("m2")).await.unwrap().unread, 1);
    assert_eq!(home.chat.read(&bo, read("m1")).await.unwrap().unread, 1);
    assert_eq!(home.chat.read(&bo, read("m2")).await.unwrap().unread, 1);
    let again = home.another();
    let conversation = g.clone();
    let view = again.get(&bo, Get { conversation }).await.unwrap();
    assert_eq!(view, home.get("bo", &g).await);
    assert_eq!(view.unread, 1);
}

#[tokio::test]
async fn conversations_come_last_active_first_a_page_at_a_time() {
    let home = Home::new();
    let ana = dot("ana");
    let mut ids = Vec::new();
    for name in ["g1", "g2", "g3", "g4", "g5"] {
        ids.push(home.chat.group(&ana, group(name, &[])).await.unwrap().id);
    }
    home.say(&ids[1], "ana", "m").await;
    let want = [1, 4, 3, 2, 0].map(|n: usize| ids[n].clone());
    let mut seen = Vec::new();
    let mut after = None;
    loop {
        let page = home
            .chat
            .list(
                &ana,
                List {
                    after,
                    limit: Some(2),
                },
            )
            .await
            .unwrap();
        assert!(page.conversations.len() <= 2);
        seen.extend(page.conversations.into_iter().map(|c| c.id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen, want);
    let bad = List {
        after: Some(Cursor("x".into())),
        limit: None,
    };
    assert_eq!(code(home.chat.list(&ana, bad).await), Code::BadRequest);
}

#[tokio::test]
async fn a_page_is_no_larger_than_an_answer_may_be_and_none_is_skipped() {
    let home = Home::new();
    let ana = dot("ana");
    let g = home.group("ana", &[]).await;
    let long = "x".repeat(140_000);
    let all: Vec<String> = (0..10).map(|n| format!("m{n}")).collect();
    for name in &all {
        home.chat.say(&ana, say(&g, name, &long)).await.unwrap();
    }
    for onward in [false, true] {
        let mut seen: Vec<String> = Vec::new();
        let mut ask = messages(&g);
        if onward {
            ask.after = Some(Cursor("0".into()));
        }
        loop {
            let page = home.chat.messages(&ana, ask.clone()).await.unwrap();
            if page.messages.is_empty() {
                assert_eq!(page.after, ask.after);
                break;
            }
            assert_eq!(page.messages.len(), if seen.len() < 9 { 3 } else { 1 });
            assert!(serde_json::to_vec(&page.messages).unwrap().len() <= MAX_ANSWER);
            let got = names(&page.messages).into_iter().map(str::to_owned);
            if onward {
                seen.extend(got);
                ask.after = page.after;
            } else {
                seen.splice(0..0, got);
                ask.before = page.before;
            }
        }
        assert_eq!(seen, all);
    }

    // The same for conversations, each shown with its last message.
    for n in 0..5 {
        let g = home
            .chat
            .group(&ana, group(&format!("h{n}"), &[]))
            .await
            .unwrap();
        home.chat.say(&ana, say(&g.id, "m", &long)).await.unwrap();
    }
    let first = home.chat.list(&ana, List::default()).await.unwrap();
    assert_eq!(first.conversations.len(), 3);
    let after = first.next;
    let rest = home
        .chat
        .list(&ana, List { after, limit: None })
        .await
        .unwrap();
    assert_eq!((rest.conversations.len(), rest.next), (3, None));

    let mut both = messages(&g);
    both.before = Some(Cursor("1".into()));
    both.after = both.before.clone();
    assert_eq!(code(home.chat.messages(&ana, both).await), Code::BadRequest);
}

#[tokio::test]
async fn a_page_has_so_many_messages() {
    let home = Home::new();
    let g = home.group("ana", &[]).await;
    for n in 0..MAX_PAGE + 5 {
        home.say(&g, "ana", &format!("m{n}")).await;
    }
    let count = async |limit| {
        let mut ask = messages(&g);
        ask.limit = limit;
        let page = home.chat.messages(&dot("ana"), ask).await.unwrap();
        page.messages.len()
    };
    assert_eq!(count(None).await, 50);
    assert_eq!(count(Some(0)).await, 1);
    assert_eq!(count(Some(u32::MAX)).await, MAX_PAGE);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_servers_over_one_store_agree() {
    let home = Home::new();
    let g = home.group("ana", &["bo"]).await;
    let other = home.another();
    let (ana, bo) = (dot("ana"), dot("bo"));
    for n in 0..20 {
        let (one, two, twice) = (format!("a{n}"), format!("b{n}"), format!("t{n}"));
        let (a, b, x, y) = tokio::join!(
            home.chat.say(&ana, say(&g, &one, "x")),
            other.say(&bo, say(&g, &two, "y")),
            // One message sent to both, as by a client that lost an answer.
            home.chat.say(&ana, say(&g, &twice, "z")),
            other.say(&ana, say(&g, &twice, "z")),
        );
        a.unwrap();
        b.unwrap();
        assert_eq!(x.unwrap(), y.unwrap());
    }
    let mut ask = messages(&g);
    ask.limit = Some(100);
    let one = home.chat.messages(&bo, ask.clone()).await.unwrap();
    assert_eq!(one, other.messages(&bo, ask).await.unwrap());
    assert_eq!(one.messages.len(), 60);
}

/// A store in which another writer gets there first, once.
struct Overtaken {
    inner: Memory,
    first: Mutex<Option<(String, String, String)>>,
}

impl Store for Overtaken {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        Box::pin(async move {
            let first = self.first.lock().unwrap().take();
            if let Some((log, id, body)) = first {
                self.inner.append(&log, &id, &body).await?;
            }
            self.inner.append(log, id, body).await
        })
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        self.inner.read(log, after, limit)
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        self.inner.changes(after, limit)
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        self.inner.changed(after)
    }
}

#[tokio::test]
async fn an_edit_overtaken_by_a_recall_is_refused_and_stays_so() {
    let store = Arc::new(Overtaken {
        inner: Memory::default(),
        first: Mutex::default(),
    });
    let home = Home::over(store.clone());
    let ana = dot("ana");
    let g = home.group("ana", &["bo"]).await;
    home.say(&g, "ana", "m").await;
    *store.first.lock().unwrap() = Some((
        format!("talk/{g}"),
        "r".into(),
        r#"{"id":"r","by":"ana","at":9,"fact":{"fact":"recalled","message":"m"}}"#.into(),
    ));
    for _ in 0..2 {
        assert_eq!(
            code(home.chat.edit(&ana, edit(&g, "e", "m", "late")).await),
            Code::Recalled
        );
    }
    let after = home.another();
    let page = after.messages(&dot("bo"), messages(&g)).await.unwrap();
    assert!(page.messages[0].recalled);
    assert_eq!(page.messages[0].edits, 0);
}

/// A store that writes, and then fails to say so.
struct Mute {
    inner: Memory,
    mute: Mutex<bool>,
}

impl Store for Mute {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        Box::pin(async move {
            let number = self.inner.append(log, id, body).await?;
            if std::mem::take(&mut *self.mute.lock().unwrap()) {
                return Err(StoreError("no answer".into()));
            }
            Ok(number)
        })
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        self.inner.read(log, after, limit)
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        self.inner.changes(after, limit)
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        self.inner.changed(after)
    }
}

#[tokio::test]
async fn a_write_whose_answer_was_lost_is_written_once() {
    let store = Arc::new(Mute {
        inner: Memory::default(),
        mute: Mutex::default(),
    });
    let home = Home::over(store.clone());
    let ana = dot("ana");
    let g = home.group("ana", &[]).await;
    *store.mute.lock().unwrap() = true;
    assert_eq!(
        code(home.chat.say(&ana, say(&g, "m", "hi")).await),
        Code::Storage
    );
    home.chat.say(&ana, say(&g, "m", "hi")).await.unwrap();
    let page = home.chat.messages(&ana, messages(&g)).await.unwrap();
    assert_eq!(names(&page.messages), ["m"]);
}

/// A store in which a log is folded past its first 500 rows only while the
/// gate is open. The words of one message are always there.
struct Gated {
    inner: Memory,
    gate: tokio::sync::watch::Sender<bool>,
}

impl Store for Gated {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        self.inner.append(log, id, body)
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        Box::pin(async move {
            if after >= 500 && limit > 1 {
                let mut gate = self.gate.subscribe();
                gate.wait_for(|open| *open).await.unwrap();
            }
            self.inner.read(log, after, limit).await
        })
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        self.inner.changes(after, limit)
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        self.inner.changed(after)
    }
}

#[tokio::test]
async fn what_is_folded_in_part_is_not_told_of_yet() {
    let store = Arc::new(Gated {
        inner: Memory::default(),
        gate: tokio::sync::watch::Sender::new(true),
    });
    let home = Home::over(store.clone());
    let g = home.group("ana", &["bo"]).await;
    let start = home.chat.updates(&dot("bo"), None).await.unwrap().after;
    home.say(&g, "ana", "m").await;
    let other = home.another();
    for n in 0..600 {
        let name = format!("m{n}");
        other.say(&dot("ana"), say(&g, &name, "x")).await.unwrap();
    }
    store.gate.send_replace(false);
    let chat = Arc::new(home.chat);
    let folding = tokio::spawn({
        let chat = chat.clone();
        async move { chat.list(&dot("bo"), List::default()).await }
    });
    // It has folded what it could and waits at the gate.
    while store.gate.receiver_count() == 0 {
        tokio::task::yield_now().await;
    }
    let (told, at) = updates(&chat, "bo", &start).await;
    assert!(told.is_empty(), "{told:?}");
    store.gate.send_replace(true);
    folding.await.unwrap().unwrap();
    let (told, _) = updates(&chat, "bo", &at).await;
    assert_eq!(told[0].place.0, "602");
}

fn views(events: Vec<Event>) -> Vec<ConversationView> {
    let view = |event| match event {
        Event::Conversation { conversation, .. } => *conversation,
        other => panic!("not of a conversation: {other:?}"),
    };
    events.into_iter().map(view).collect()
}

/// What `by` is told of after `after`: the conversations, and where to go on.
async fn updates(chat: &Chat, by: &str, after: &Cursor) -> (Vec<ConversationView>, Cursor) {
    let updates = chat.updates(&dot(by), Some(after)).await.unwrap();
    assert!(!updates.more);
    (views(updates.events), updates.after)
}

async fn now(chat: &Chat, by: &str) -> Cursor {
    let updates = chat.updates(&dot(by), None).await.unwrap();
    assert_eq!(updates.events, []);
    updates.after
}

async fn changes(chat: &Chat, by: &str, of: &ConversationId, after: &Cursor) -> Changed {
    let ask = Changes {
        conversation: of.clone(),
        after: after.clone(),
        limit: None,
    };
    chat.changes(&dot(by), ask).await.unwrap()
}

#[tokio::test]
async fn a_follower_is_told_once_of_each_conversation_as_it_is_now() {
    let home = Home::new();
    let start = now(&home.chat, "bo").await;
    let g = home.group("ana", &["bo"]).await;
    for n in 0..3 {
        home.say(&g, "ana", &format!("m{n}")).await;
    }
    let with = dot("cy");
    let other = home.chat.direct(&dot("ana"), Direct { with }).await;
    let other = other.unwrap().id;

    let (told, after) = updates(&home.chat, "bo", &start).await;
    assert_eq!(told, [home.get("bo", &g).await]);
    assert_eq!(told[0].unread, 3);
    let (told, _) = updates(&home.chat, "ana", &start).await;
    assert_eq!(told.len(), 2);

    // What others say elsewhere is not bo's to hear.
    home.say(&other, "cy", "x").await;
    let (told, after) = updates(&home.chat, "bo", &after).await;
    assert_eq!(told, []);

    // Reading is told to the reader's devices alone, being asked for or not.
    let ana = now(&home.chat, "ana").await;
    let read = Read {
        conversation: g.clone(),
        message: id("m1"),
    };
    home.chat.read(&dot("bo"), read).await.unwrap();
    let (told, after) = updates(&home.chat, "bo", &after).await;
    assert_eq!(told[0].unread, 1);
    assert_eq!(updates(&home.chat, "ana", &ana).await.0, []);

    // An old message edited, by a server that has only just started.
    let another = home.another();
    home.chat
        .edit(&dot("ana"), edit(&g, "e", "m0", "new"))
        .await
        .unwrap();
    let (told, _) = updates(&another, "bo", &after).await;
    assert_eq!(told.len(), 1);
    let changed = changes(&another, "bo", &g, &Cursor("0".into())).await;
    assert_eq!(changed.messages[0].blocks, text("new"));
}

#[tokio::test]
async fn someone_who_joins_is_told_of_it() {
    let home = Home::new();
    let g = home.group("ana", &[]).await;
    home.say(&g, "ana", "before").await;
    let start = now(&home.chat, "bo").await;
    let add = Add {
        conversation: g.clone(),
        id: id("a"),
        members: vec![dot("bo")],
    };
    home.chat.add(&dot("ana"), add).await.unwrap();
    let (told, _) = updates(&home.chat, "bo", &start).await;
    assert_eq!(told[0].id, g);
    assert_eq!(told[0].last, None);

    // An edit of what was said before is not theirs to see.
    home.chat
        .edit(&dot("ana"), edit(&g, "e", "before", "still"))
        .await
        .unwrap();
    home.say(&g, "ana", "after").await;
    let zero = Cursor("0".into());
    assert_eq!(
        names(&changes(&home.chat, "bo", &g, &zero).await.messages),
        ["after"]
    );
    assert_eq!(
        names(&changes(&home.chat, "ana", &g, &zero).await.messages),
        ["before", "after"]
    );
}

/// What a host makes an index of: every message as it is now, and who sees
/// which.
#[tokio::test]
async fn a_host_is_told_of_every_message_and_finds_only_what_a_dot_sees() {
    let home = Home::new();
    let (ana, bo) = (dot("ana"), dot("bo"));
    let g = home.group("ana", &[]).await;
    for name in ["old", "gone", "own"] {
        home.say(&g, "ana", name).await;
    }
    let (chat, zero) = (&home.chat, 0);
    chat.edit(&ana, edit(&g, "e", "own", "new")).await.unwrap();
    chat.recall(&ana, recall(&g, "r", "gone")).await.unwrap();
    let told = chat.touched(&g, zero).await.unwrap();
    let says: Vec<_> = (told.messages.iter())
        .map(|m| (m.id.as_str(), m.number, m.blocks.clone()))
        .collect();
    let all = [
        ("old", 2, text("old")),
        ("gone", 3, vec![]),
        ("own", 4, text("new")),
    ];
    assert_eq!((says, told.after, told.more), (all.to_vec(), 6, false));

    // Whoever hears of a log knows which conversation to ask of.
    let logs = home.store.changes(0, 9).await.unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(conversation_of(&logs[0].log), Some(g.clone()));
    assert_eq!(conversation_of("dot/ana"), None);

    // From there on only what is new, of an older message too; who joins and
    // who reacts is nothing said.
    let add = Add {
        conversation: g.clone(),
        id: id("a"),
        members: vec![bo.clone()],
    };
    chat.add(&ana, add).await.unwrap();
    let none = chat.touched(&g, told.after).await.unwrap();
    assert_eq!((none.messages.len(), none.after, none.more), (0, 7, false));
    chat.edit(&ana, edit(&g, "e2", "old", "older"))
        .await
        .unwrap();
    home.say(&g, "ana", "late").await;
    let told = home.another().touched(&g, none.after).await.unwrap();
    let names: Vec<_> = told.messages.iter().map(|m| m.id.as_str()).collect();
    assert_eq!((names, told.after), (vec!["old", "late"], 9));

    // A page at a time.
    for n in 0..MAX_PAGE {
        home.say(&g, "ana", &format!("m{n}")).await;
    }
    let told = chat.touched(&g, zero).await.unwrap();
    assert_eq!((told.after, told.more), (MAX_PAGE as u64, true));
    let rest = chat.touched(&g, told.after).await.unwrap();
    assert_eq!((rest.messages.len(), rest.more), (9, false));

    // Each sees what they see, whatever they ask for.
    assert_eq!(chat.sight(&ana).await.unwrap(), [(g.clone(), 1)]);
    assert_eq!(chat.sight(&bo).await.unwrap(), [(g.clone(), 7)]);
    assert_eq!(chat.sight(&dot("cy")).await.unwrap(), []);
    let direct = chat.direct(&ana, Direct { with: bo.clone() }).await;
    let direct = direct.unwrap().id;
    home.say(&direct, "ana", "aside").await;
    let mut asked = ["late", "own", "gone", "old", "never"].map(|m| (g.clone(), id(m)));
    asked[4] = (direct, id("aside"));
    asked.swap(1, 4);
    let found = async |who: &Dot| {
        let found = chat.found(who, &asked).await.unwrap();
        let says = found.into_iter().map(|m| (m.id.to_string(), m.blocks));
        says.collect::<Vec<_>>()
    };
    let aside = ("aside".into(), text("aside"));
    let (late, own) = (("late".into(), text("late")), ("own".into(), text("new")));
    let old = ("old".into(), text("older"));
    assert_eq!(found(&ana).await, [late.clone(), aside.clone(), old, own]);
    assert_eq!(found(&bo).await, [late, aside]);
    assert_eq!(found(&dot("cy")).await, []);
}

#[tokio::test]
async fn groups_are_found_by_what_they_are_called() {
    let home = Home::new();
    let (ana, bo) = (dot("ana"), dot("bo"));
    let make = async |by: &Dot, id: &str, name: &str| {
        let mut ask = group(name, &["bo"]);
        ask.id = self::id(id);
        home.chat.group(by, ask).await.unwrap().id
    };
    let trip = make(&ana, "a", "trip").await;
    let trips = make(&ana, "b", "old-trips").await;
    make(&dot("cy"), "c", "trip-of-cy").await;
    make(&ana, "d", "food").await;
    let direct = Direct { with: bo.clone() };
    home.chat.direct(&ana, direct).await.unwrap();
    home.clock.store(9, Ordering::SeqCst);
    home.say(&trip, "ana", "m").await;

    let find = async |who: &Dot, most: usize| {
        let named = |name: &str, _: &str| name.contains("trip");
        let found = home.chat.groups(who, named, most).await.unwrap();
        found.into_iter().map(|g| g.id).collect::<Vec<_>>()
    };
    assert_eq!(find(&ana, 9).await, [trip.clone(), trips]);
    assert_eq!(find(&ana, 1).await, [trip]);
    assert_eq!(find(&bo, 9).await.len(), 3);
    assert_eq!(find(&dot("dee"), 9).await, []);
}

/// After a start, all of a dot's read marks are known by one change: whoever
/// was told of some and cut off is still told of the rest.
#[tokio::test]
async fn stopping_between_two_of_one_change_misses_none() {
    let home = Home::new();
    let bo = dot("bo");
    let mut all = Vec::new();
    for name in ["g1", "g2", "g3"] {
        let made = home.chat.group(&dot("ana"), group(name, &["bo"])).await;
        let g = made.unwrap().id;
        home.say(&g, "ana", "m").await;
        all.push(g);
    }
    let start = now(&home.chat, "bo").await;
    for g in &all {
        let read = Read {
            conversation: g.clone(),
            message: id("m"),
        };
        home.chat.read(&bo, read).await.unwrap();
    }
    all.sort();
    let restarted = home.another();
    let first = restarted.updates(&bo, Some(&start)).await.unwrap();
    let told: Vec<_> = views(first.events.clone())
        .into_iter()
        .map(|v| v.id)
        .collect();
    assert_eq!(told, all);
    for (n, event) in first.events.iter().enumerate() {
        let Event::Conversation { cursor, .. } = event else {
            panic!("not of a conversation: {event:?}");
        };
        let (rest, _) = updates(&restarted, "bo", cursor).await;
        let rest: Vec<_> = rest.into_iter().map(|v| v.id).collect();
        assert_eq!(rest, all[n + 1..]);
    }
}

#[tokio::test]
async fn updates_come_in_pages_with_none_skipped() {
    let home = Home::new();
    let start = now(&home.chat, "ana").await;
    for n in 0..MAX_PAGE + 5 {
        let ask = group(&format!("g{n}"), &[]);
        home.chat.group(&dot("ana"), ask).await.unwrap();
    }
    let first = home.chat.updates(&dot("ana"), Some(&start)).await.unwrap();
    assert_eq!((first.events.len(), first.more), (MAX_PAGE, true));
    let (rest, _) = updates(&home.chat, "ana", &first.after).await;
    let got: Vec<String> = views(first.events)
        .into_iter()
        .chain(rest)
        .map(|view| view.name)
        .collect();
    let made: Vec<String> = (0..MAX_PAGE + 5).map(|n| format!("g{n}")).collect();
    assert_eq!(got, made);
}

#[tokio::test]
async fn what_changed_in_a_conversation_is_told_once_as_it_reads_now() {
    let home = Home::new();
    let ana = dot("ana");
    let g = home.group("ana", &["bo"]).await;
    for name in ["old", "edited", "recalled"] {
        home.say(&g, "ana", name).await;
    }
    let place = home.get("bo", &g).await.place;
    assert_eq!(changes(&home.chat, "bo", &g, &place).await.messages, []);

    home.chat
        .edit(&ana, edit(&g, "e1", "edited", "a"))
        .await
        .unwrap();
    home.say(&g, "bo", "new").await;
    home.chat
        .recall(&ana, recall(&g, "r1", "recalled"))
        .await
        .unwrap();
    home.chat
        .edit(&ana, edit(&g, "e2", "edited", "b"))
        .await
        .unwrap();
    let told = changes(&home.chat, "bo", &g, &place).await;
    assert_eq!(names(&told.messages), ["edited", "new", "recalled"]);
    assert_eq!(told.messages[0].blocks, text("b"));
    assert!(told.messages[2].recalled);
    assert!(!told.more);
    assert_eq!(told.after, home.get("bo", &g).await.place);

    // The same, one at a time.
    let (mut after, mut got) = (place.clone(), Vec::new());
    loop {
        let ask = Changes {
            conversation: g.clone(),
            after,
            limit: Some(1),
        };
        let page = home.chat.changes(&dot("bo"), ask).await.unwrap();
        got.extend(page.messages);
        after = page.after;
        if !page.more {
            break;
        }
    }
    // Each page tells anew: the message edited twice comes with either edit.
    assert_eq!(names(&got), ["edited", "new", "recalled", "edited"]);

    let ask = Changes {
        conversation: g,
        after: place,
        limit: None,
    };
    assert_eq!(
        code(home.chat.changes(&dot("cy"), ask).await),
        Code::NotFound
    );
}

#[tokio::test]
async fn an_entry_left_out_is_not_told_of() {
    let home = Home::new();
    let g = home.group("ana", &["bo"]).await;
    home.say(&g, "ana", "m").await;
    let place = home.get("bo", &g).await.place;
    // Written by another server that had not seen that m is ana's.
    let late = r#"{"id":"l","by":"bo","at":9,"fact":{"fact":"recalled","message":"m"}}"#;
    let log = format!("talk/{g}");
    home.store.append(&log, "l", late).await.unwrap();
    let told = changes(&home.chat, "bo", &g, &place).await;
    assert_eq!((told.messages, told.more), (vec![], false));
    assert_ne!(told.after, place);
}

#[tokio::test]
async fn a_cursor_from_a_later_state_than_the_logs_is_refused() {
    let home = Home::new();
    let g = home.group("ana", &[]).await;
    home.say(&g, "ana", "m").await;
    let (later, place) = (
        now(&home.chat, "ana").await,
        home.get("ana", &g).await.place,
    );

    // The logs, put back as they were before m was said.
    let copy = Home::new();
    copy.group("ana", &[]).await;
    let ana = dot("ana");
    let updates = copy.chat.updates(&ana, Some(&later)).await;
    assert_eq!(code(updates), Code::ResumeExpired);
    let ask = Changes {
        conversation: g,
        after: place,
        limit: None,
    };
    assert_eq!(
        code(copy.chat.changes(&ana, ask).await),
        Code::ResumeExpired
    );
    for bad in ["", "x", "1.", "1.x", "-1", "1.group_00"] {
        let updates = copy.chat.updates(&ana, Some(&Cursor(bad.into()))).await;
        assert_eq!(code(updates), Code::BadRequest, "{bad:?}");
    }
}

fn remove(of: &ConversationId, name: &str, members: &[&str]) -> Remove {
    Remove {
        conversation: of.clone(),
        id: id(name),
        members: members.iter().map(|m| dot(m)).collect(),
    }
}

#[tokio::test]
async fn whoever_leaves_is_told_so_and_no_more() {
    let home = Home::new();
    let bo = dot("bo");
    let g = home.group("ana", &["bo", "cy"]).await;
    let start = now(&home.chat, "bo").await;
    // Sent twice, as by a client that lost the first answer.
    for _ in 0..2 {
        let left = home.chat.remove(&bo, remove(&g, "r", &["bo"])).await;
        assert_eq!(left.unwrap().conversation, None);
    }
    assert_eq!(home.get("ana", &g).await.members, [dot("ana"), dot("cy")]);
    // Under that id, but not what was asked then; and by someone else.
    for (by, members) in [("bo", ["cy"]), ("di", ["bo"])] {
        let other = home.chat.remove(&dot(by), remove(&g, "r", &members)).await;
        assert_eq!(code(other), Code::NotFound);
    }
    home.say(&g, "ana", "m").await;

    for chat in [&home.chat, &home.another()] {
        let told = chat.updates(&bo, Some(&start)).await.unwrap().events;
        let [
            Event::Left {
                conversation,
                cursor,
            },
        ] = &told[..]
        else {
            panic!("not that they left: {told:?}");
        };
        assert_eq!(*conversation, g);
        let after = chat.updates(&bo, Some(cursor)).await.unwrap();
        assert_eq!(after.events, []);
        let mine = chat.list(&bo, List::default()).await.unwrap();
        assert_eq!(mine.conversations, []);
        let conversation = g.clone();
        let get = chat.get(&bo, Get { conversation }).await;
        assert_eq!(code(get), Code::NotFound);
    }

    // Back again: told of the group, and no longer that they left it.
    let add = Add {
        conversation: g.clone(),
        id: id("a"),
        members: vec![dot("bo")],
    };
    home.chat.add(&dot("ana"), add).await.unwrap();
    let (told, _) = updates(&home.chat, "bo", &start).await;
    assert_eq!((told.len(), &told[0].last), (1, &None));
}

#[tokio::test]
async fn others_are_taken_out_by_the_keeper_or_once_they_are_gone() {
    let home = Home::new();
    let (ana, bo) = (dot("ana"), dot("bo"));
    let g = home.group("ana", &["bo", "cy", "di"]).await;
    assert_eq!(home.get("bo", &g).await.keeper, Some(ana.clone()));
    let refused = home.chat.remove(&bo, remove(&g, "r1", &["cy"])).await;
    assert_eq!(code(refused), Code::NotKeeper);
    // Nobody there: nothing is written.
    let place = home.get("ana", &g).await.place;
    let none = home.chat.remove(&bo, remove(&g, "r2", &["ed"])).await;
    assert_eq!(none.unwrap().conversation.unwrap().place, place);

    home.chat
        .remove(&ana, remove(&g, "r3", &["cy"]))
        .await
        .unwrap();
    home.directory.1.lock().unwrap().push(ana.clone());
    let both = home
        .chat
        .remove(&bo, remove(&g, "r4", &["ana", "di"]))
        .await;
    assert_eq!(code(both), Code::NotKeeper, "di is not gone");
    let out = home.chat.remove(&bo, remove(&g, "r5", &["ana"])).await;
    let now = out.unwrap().conversation.unwrap();
    assert_eq!(
        (now.members, now.keeper),
        (vec![bo.clone(), dot("di")], Some(bo))
    );
}

#[tokio::test]
async fn whoever_the_host_no_longer_lets_in_is_out_of_every_group() {
    let home = Home::new();
    let kept = home.group("bo", &["ana", "cy"]).await;
    let other = home.chat.group(&dot("ana"), group("h", &["bo"])).await;
    let other = other.unwrap().id;
    let without = home.chat.group(&dot("ana"), group("i", &["cy"])).await;
    let without = without.unwrap();
    let with = Direct { with: dot("ana") };
    let direct = home.chat.direct(&dot("bo"), with).await.unwrap().id;
    for to in [&kept, &other, &direct] {
        home.say(to, "bo", "hello").await;
    }
    let before = now(&home.chat, "bo").await;

    home.chat.leave(&[dot("bo")]).await.unwrap();
    for id in [&kept, &other] {
        let get = Get {
            conversation: id.clone(),
        };
        let bo = home.chat.get(&dot("bo"), get).await;
        assert_eq!(code(bo), Code::NotFound);
        // What they said is there for those who are.
        let ana = home.get("ana", id).await;
        assert!(!ana.members.contains(&dot("bo")));
        assert_eq!(ana.last.unwrap().by, dot("bo"));
    }
    assert_eq!(home.get("ana", &kept).await.keeper, Some(dot("ana")));
    // A direct conversation is the other's too, and one they were never in
    // is as it was.
    assert_eq!(home.get("bo", &direct).await.members.len(), 2);
    assert_eq!(home.get("ana", &without.id).await, without);
    let told = home.chat.updates(&dot("bo"), Some(&before)).await.unwrap();
    let left = |event: &Event| matches!(event, Event::Left { .. });
    assert_eq!(told.events.iter().filter(|e| left(e)).count(), 2);

    // Again there is nothing to do.
    let place = home.get("ana", &kept).await.place;
    home.chat.leave(&[dot("bo")]).await.unwrap();
    assert_eq!(home.get("ana", &kept).await.place, place);

    // Added again, they see it from there on.
    let add = Add {
        conversation: kept.clone(),
        id: id("again"),
        members: vec![dot("bo")],
    };
    home.chat.add(&dot("ana"), add).await.unwrap();
    assert_eq!(home.get("bo", &kept).await.last, None);
}

#[tokio::test]
async fn a_group_everyone_has_left_has_nobody_in_it() {
    let home = Home::new();
    home.group("ana", &["bo"]).await;
    let with = Direct { with: dot("cy") };
    home.chat.direct(&dot("ana"), with).await.unwrap();
    let mut there = home.chat.in_groups().await.unwrap();
    there.sort();
    assert_eq!(there, [dot("ana"), dot("bo")]);
    home.chat.leave(&there).await.unwrap();
    assert_eq!(home.chat.in_groups().await.unwrap(), []);
    assert_eq!(home.another().in_groups().await.unwrap(), []);
}

#[tokio::test]
async fn a_reaction_is_heard_of_and_counts_as_no_message() {
    let home = Home::new();
    let everyone: Vec<String> = (0..12).map(|n| format!("p{n:02}")).collect();
    let names: Vec<&str> = everyone.iter().map(String::as_str).collect();
    let g = home.group("ana", &names).await;
    home.say(&g, "ana", "m").await;
    let react = |name: &str, on: bool| React {
        conversation: g.clone(),
        id: id(name),
        message: id("m"),
        emoji: "👍".into(),
        on,
    };
    let (start, place) = (
        now(&home.chat, "ana").await,
        home.get("ana", &g).await.place,
    );
    for by in &names {
        let seen = home.chat.react(&dot(by), react(by, true)).await.unwrap();
        assert!(seen.reactions[0].mine);
    }
    let (told, after) = updates(&home.chat, "ana", &start).await;
    assert_eq!((told.len(), told[0].unread), (1, 0));
    let changed = changes(&home.chat, "ana", &g, &place).await;
    let [message] = &changed.messages[..] else {
        panic!("told more than once: {changed:?}");
    };
    let reaction = &message.reactions[0];
    assert_eq!((reaction.count, reaction.mine), (12, false));
    assert_eq!(reaction.by.len(), MAX_NAMED);

    // As it is already: nothing is written, so nobody is woken.
    let first = dot(names[0]);
    home.chat.react(&first, react("again", true)).await.unwrap();
    assert_eq!(updates(&home.chat, "ana", &after).await.0, []);
    // Taken back; then the first one sent again changes nothing.
    home.chat.react(&first, react("off", false)).await.unwrap();
    let late = home.chat.react(&first, react(names[0], true)).await;
    assert_eq!(late.unwrap().reactions[0].count, 11);
    let outside = home.chat.react(&dot("cy"), react("x", true)).await;
    assert_eq!(code(outside), Code::NotFound);
}

#[tokio::test]
async fn those_kept_apart_no_longer_react_and_may_take_back() {
    let home = Home::new();
    let (ana, with) = (dot("ana"), dot("bo"));
    let direct = home.chat.direct(&ana, Direct { with }).await.unwrap().id;
    home.say(&direct, "bo", "m").await;
    let react = |name: &str, emoji: &str, on: bool| React {
        conversation: direct.clone(),
        id: id(name),
        message: id("m"),
        emoji: emoji.into(),
        on,
    };
    home.chat
        .react(&ana, react("r1", "👍", true))
        .await
        .unwrap();
    home.directory.part("ana", "bo");
    let more = home.chat.react(&ana, react("r2", "🎉", true)).await;
    assert_eq!(code(more), Code::Unreachable);
    let back = home.chat.react(&ana, react("r3", "👍", false)).await;
    assert_eq!(back.unwrap().reactions, []);
}

/// As a file that was damaged, or that a newer program wrote to.
#[tokio::test]
async fn an_entry_that_does_not_read_stops_its_conversation_alone() {
    let home = Home::new();
    let (ana, bo) = (dot("ana"), dot("bo"));
    let g = home.group("ana", &["bo"]).await;
    home.say(&g, "ana", "m").await;
    let start = now(&home.chat, "bo").await;
    let odd = r#"{"id":"o","by":"ana","at":9,"fact":{"fact":"sang","song":"la"}}"#;
    for (log, name) in [
        (format!("talk/{g}"), "o"),
        ("talk/not a conversation".into(), "o"),
        ("dot/bo".into(), "o"),
        (
            format!("talk/{}", ConversationId::direct(&ana, &dot("cy"))),
            "begin",
        ),
    ] {
        home.store.append(&log, name, odd).await.unwrap();
    }
    for chat in [&home.chat, &home.another()] {
        let conversation = g.clone();
        let get = chat.get(&bo, Get { conversation }).await;
        assert_eq!(code(get), Code::Storage);
        let say = chat.say(&ana, say(&g, "m2", "hi")).await;
        assert_eq!(code(say), Code::Storage);
        let conversation = g.clone();
        let outside = chat.get(&dot("cy"), Get { conversation }).await;
        assert_eq!(code(outside), Code::NotFound);
        let begun = chat.direct(&ana, Direct { with: dot("cy") }).await;
        assert_eq!(code(begun), Code::Storage);

        // Everything else goes on, the mark after the odd one included.
        let direct = chat.direct(&ana, Direct { with: bo.clone() }).await;
        let direct = direct.unwrap().id;
        chat.say(&ana, self::say(&direct, "d", "hi")).await.unwrap();
        let read = Read {
            conversation: direct.clone(),
            message: id("d"),
        };
        assert_eq!(chat.read(&bo, read).await.unwrap().unread, 0);
        let listed = chat.list(&bo, List::default()).await.unwrap();
        assert_eq!(listed.conversations.len(), 1);
        let (told, _) = updates(chat, "bo", &start).await;
        assert_eq!((told.len(), &told[0].id), (1, &direct));
    }
}

/// A file of `size` bytes; `n` tells it from others.
fn bytes(n: u8, size: u64) -> Bytes {
    Bytes {
        file: format!("{n:064x}").parse().unwrap(),
        size,
    }
}

fn photo(Bytes { file, size }: Bytes, preview: Option<Bytes>) -> Block {
    Block::File {
        file,
        size,
        name: "a.jpg".into(),
        media: "image/jpeg".into(),
        picture: Some(Picture {
            width: 4,
            height: 3,
            preview,
        }),
    }
}

impl Home {
    async fn say_photo(
        &self,
        to: &ConversationId,
        name: &str,
        photo: Block,
    ) -> Result<MessageView, Fault> {
        let say = Say {
            blocks: vec![photo],
            ..say(to, name, "")
        };
        self.chat.say(&dot("ana"), say).await
    }

    async fn may_download(
        &self,
        who: &str,
        of: &ConversationId,
        message: &str,
        file: &Bytes,
    ) -> Result<(), Fault> {
        let ask = Download {
            conversation: of.clone(),
            message: id(message),
            file: file.file.clone(),
            offset: 0,
        };
        self.chat.may_download(&dot(who), &ask).await
    }

    async fn has(&self, of: &ConversationId, file: &Bytes) -> bool {
        use files::Files;
        self.files.size(of, &file.file).await.unwrap().is_some()
    }
}

#[tokio::test]
async fn a_message_has_a_file_that_is_here() {
    let home = Home::new();
    let group = home.group("ana", &["bo"]).await;
    let (large, small) = (bytes(1, 900), bytes(2, 30));
    let both = || photo(large.clone(), Some(small.clone()));

    let refused = home.say_photo(&group, "m", both()).await.unwrap_err();
    assert_eq!(refused.code, Code::NoFile);
    home.files.put(&group, &large);
    let refused = home.say_photo(&group, "m", both()).await.unwrap_err();
    assert_eq!(refused.code, Code::NoFile, "the preview is not");
    home.files.put(&group, &small);
    let lie = photo(bytes(1, 901), None);
    let refused = home.say_photo(&group, "m", lie).await.unwrap_err();
    assert_eq!(refused.code, Code::BadContent);
    let said = home.say_photo(&group, "m", both()).await.unwrap();
    assert_eq!(said.blocks, [both()]);

    // Another conversation of the same people does not have it.
    let with = Direct { with: dot("bo") };
    let other = home.chat.direct(&dot("ana"), with).await.unwrap().id;
    let refused = home.say_photo(&other, "n", both()).await.unwrap_err();
    assert_eq!(refused.code, Code::NoFile);
}

#[tokio::test]
async fn a_file_is_for_whoever_sees_its_message() {
    let home = Home::new();
    let group = home.group("ana", &["bo"]).await;
    let (large, small, other) = (bytes(1, 900), bytes(2, 30), bytes(3, 1));
    home.files.put(&group, &large);
    home.files.put(&group, &small);
    let both = photo(large.clone(), Some(small.clone()));
    home.say_photo(&group, "m", both).await.unwrap();
    home.say(&group, "ana", "words").await;
    let add = Add {
        conversation: group.clone(),
        id: id("a"),
        members: vec![dot("cy")],
    };
    home.chat.add(&dot("ana"), add).await.unwrap();

    home.may_download("bo", &group, "m", &large).await.unwrap();
    home.may_download("bo", &group, "m", &small).await.unwrap();
    let refused = |who, message, file| {
        let home = &home;
        let group = &group;
        async move {
            let asked = home.may_download(who, group, message, file).await;
            asked.unwrap_err().code
        }
    };
    assert_eq!(refused("bo", "words", &large).await, Code::NotFound);
    assert_eq!(refused("bo", "m", &other).await, Code::NotFound);
    assert_eq!(
        refused("cy", "m", &large).await,
        Code::NotFound,
        "from before"
    );
    assert_eq!(refused("di", "m", &large).await, Code::NotFound);

    // An edit may leave a file out, and a recall leaves them all out.
    let edit = |name: &str, blocks| Edit {
        conversation: group.clone(),
        id: id(name),
        message: id("m"),
        blocks,
    };
    let less = edit("e1", vec![photo(large.clone(), None)]);
    home.chat.edit(&dot("ana"), less).await.unwrap();
    home.may_download("bo", &group, "m", &large).await.unwrap();
    assert_eq!(refused("bo", "m", &small).await, Code::NotFound);
    let more = edit("e2", vec![photo(other.clone(), None)]);
    let not_here = home.chat.edit(&dot("ana"), more).await.unwrap_err();
    assert_eq!(not_here.code, Code::NoFile);
    let recall = Recall {
        conversation: group.clone(),
        id: id("r"),
        message: id("m"),
    };
    home.chat.recall(&dot("ana"), recall).await.unwrap();
    assert_eq!(refused("bo", "m", &large).await, Code::NotFound);
}

#[tokio::test]
async fn who_may_not_say_it_may_not_send_a_file_for_it() {
    let home = Home::new();
    let group = home.group("ana", &["bo"]).await;
    let may = |who: &str, conversation: &ConversationId, size| {
        let ask = Upload {
            conversation: conversation.clone(),
            size,
        };
        let (home, who) = (&home, dot(who));
        async move { home.chat.may_upload(&who, &ask).await.map_err(|f| f.code) }
    };
    assert_eq!(may("bo", &group, MAX_FILE).await, Ok(()));
    assert_eq!(may("bo", &group, MAX_FILE + 1).await, Err(Code::TooLarge));
    assert_eq!(may("cy", &group, 1).await, Err(Code::NotFound));
    let with = Direct { with: dot("bo") };
    let direct = home.chat.direct(&dot("ana"), with).await.unwrap().id;
    assert_eq!(may("ana", &direct, 1).await, Ok(()));
    home.directory.part("ana", "bo");
    assert_eq!(may("ana", &direct, 1).await, Err(Code::Unreachable));
    assert_eq!(may("ana", &group, 1).await, Ok(()), "a group outlives it");
}

#[tokio::test]
async fn a_sweep_takes_what_no_message_has() {
    let home = Home::new();
    let group = home.group("ana", &["bo"]).await;
    let (kept, preview, recalled, never, new) = (
        bytes(1, 1),
        bytes(2, 1),
        bytes(3, 1),
        bytes(4, 1),
        bytes(5, 1),
    );
    for file in [&kept, &preview, &recalled, &never] {
        home.files.put(&group, file);
    }
    let first = photo(kept.clone(), Some(preview.clone()));
    home.say_photo(&group, "m1", first).await.unwrap();
    let second = photo(recalled.clone(), None);
    home.say_photo(&group, "m2", second.clone()).await.unwrap();
    // Not in the logs, so nothing is known of it.
    let elsewhere = ConversationId::direct(&dot("x"), &dot("y"));
    home.files.put(&elsewhere, &never);
    let recall = Recall {
        conversation: group.clone(),
        id: id("r"),
        message: id("m2"),
    };
    home.chat.recall(&dot("ana"), recall).await.unwrap();

    home.chat.sweep().await.unwrap();
    assert!(home.has(&group, &never).await, "too soon");
    home.files.age();
    home.files.put(&group, &new);
    // A server that has just started knows as much.
    home.another().sweep().await.unwrap();
    for (file, there) in [
        (&kept, true),
        (&preview, true),
        (&recalled, false),
        (&never, false),
        (&new, true),
    ] {
        assert_eq!(home.has(&group, file).await, there, "{file:?}");
    }
    assert!(home.has(&elsewhere, &never).await);
    // Said again as it was, it is the message it was, whatever became of
    // the file.
    let again = home.say_photo(&group, "m2", second).await.unwrap();
    assert!(again.recalled);
}

/// A store that takes its time: others go on whenever it is asked. While
/// `held` it answers nobody who reads a log.
#[derive(Default)]
struct Slow {
    store: Memory,
    held: tokio::sync::RwLock<()>,
    asked: AtomicU64,
}

impl Store for Slow {
    fn append<'a>(&'a self, log: &'a str, id: &'a str, body: &'a str) -> Answer<'a, u64> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            let number = self.store.append(log, id, body).await;
            tokio::task::yield_now().await;
            number
        })
    }

    fn read<'a>(&'a self, log: &'a str, after: u64, limit: usize) -> Answer<'a, Vec<Row>> {
        Box::pin(async move {
            let _held = self.held.read().await;
            tokio::task::yield_now().await;
            self.store.read(log, after, limit).await
        })
    }

    fn changes(&self, after: u64, limit: usize) -> Answer<'_, Vec<Change>> {
        Box::pin(async move {
            self.asked.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.store.changes(after, limit).await
        })
    }

    fn changed(&self, after: u64) -> Answer<'_, ()> {
        self.store.changed(after)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn many_who_speak_at_once_are_each_heard_once() {
    let home = Arc::new(Home::over(Arc::new(Slow::default())));
    let group = home.group("ana", &["bo", "cy"]).await;
    let mut said = tokio::task::JoinSet::new();
    for n in 0..200 {
        let (home, group) = (home.clone(), group.clone());
        said.spawn(async move {
            // Each twice, as a retry that does not wait for an answer.
            let by = ["ana", "bo", "cy"][n / 2 % 3];
            home.say(&group, by, &format!("m{}", n / 2)).await
        });
    }
    let mut heard = Vec::new();
    while let Some(message) = said.join_next().await {
        heard.push(message.unwrap().id);
    }
    heard.sort();
    heard.dedup();
    assert_eq!(heard.len(), 100);
    assert_eq!(home.get("ana", &group).await.place.0, "101");
    // Another server reads the very same.
    let messages = Messages {
        conversation: group,
        thread: None,
        before: None,
        after: None,
        limit: Some(100),
    };
    let here = home.chat.messages(&dot("ana"), messages.clone()).await;
    let there = home.another().messages(&dot("ana"), messages).await;
    assert_eq!(here.as_ref().unwrap().messages.len(), 100);
    assert_eq!(here.unwrap(), there.unwrap());
}

#[tokio::test]
async fn many_who_ask_at_once_ask_the_store_once_or_twice() {
    let slow = Arc::new(Slow::default());
    let home = Arc::new(Home::over(slow.clone()));
    let group = home.group("ana", &["bo"]).await;
    let before = slow.asked.load(Ordering::SeqCst);
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..100 {
        let (home, group) = (home.clone(), group.clone());
        asked.spawn(async move { home.get("bo", &group).await });
    }
    while let Some(view) = asked.join_next().await {
        view.unwrap();
    }
    let times = slow.asked.load(Ordering::SeqCst) - before;
    assert!(times <= 2, "{times} times");
}

#[tokio::test]
async fn nobody_waits_for_what_another_reads() {
    let slow = Arc::new(Slow::default());
    let home = Arc::new(Home::over(slow.clone()));
    let group = home.group("ana", &["bo"]).await;
    let empty = home.group("bo", &[]).await;
    home.say(&group, "ana", "m").await;

    // The disk does not answer whoever reads what was said.
    let held = slow.held.write().await;
    let reading = {
        let (home, group) = (home.clone(), group.clone());
        tokio::spawn(async move { home.get("ana", &group).await })
    };
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(!reading.is_finished());
    assert_eq!(home.get("bo", &empty).await.last, None);
    drop(held);
    assert!(reading.await.unwrap().last.is_some());
}
