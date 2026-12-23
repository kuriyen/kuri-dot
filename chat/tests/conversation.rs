//! A conversation's rules, through what its log makes of it.

use kuri_dot_chat::conversation::{MAX_EDITS, MAX_MEMBERS, MAX_REACTIONS, MAX_UNREAD};
use kuri_dot_chat::{Block, Code, Conversation, Dot, Entry, Fact, Fault, MessageId, Page};

fn dot(s: &str) -> Dot {
    s.parse().unwrap()
}

fn id(s: &str) -> MessageId {
    s.parse().unwrap()
}

fn text(s: &str) -> Vec<Block> {
    vec![Block::Text { text: s.into() }]
}

fn mention(s: &str) -> Vec<Block> {
    vec![Block::Mention { dot: dot(s) }]
}

/// A log and what it folds to, written to as a server does: checked, then
/// appended, then folded.
struct Log {
    entries: Vec<Entry>,
    folded: Conversation,
}

impl Log {
    fn begin(by: &str, fact: Fact) -> Log {
        let first = entry("begin", by, 1, fact);
        Log {
            folded: Conversation::begin(1, &first).unwrap(),
            entries: vec![first],
        }
    }

    fn group(by: &str, members: &[&str]) -> Log {
        Log::begin(by, group("home", members))
    }

    /// Appends without asking first, as a writer does that was overtaken.
    fn append(&mut self, name: &str, by: &str, fact: Fact) -> Result<u64, Fault> {
        let number = self.entries.len() as u64 + 1;
        let entry = entry(name, by, number, fact);
        let checked = self.folded.check(&entry);
        let applied = self.folded.apply(number, &entry);
        assert_eq!(checked, applied, "check and apply agree");
        self.entries.push(entry);
        applied.map(|()| number)
    }

    fn say(&mut self, name: &str, by: &str) -> u64 {
        self.append(name, by, said(text(name), None)).unwrap()
    }

    fn reply(&mut self, name: &str, by: &str, to: &str) -> Result<u64, Fault> {
        self.append(name, by, said(text(name), Some(to)))
    }

    fn refused(&mut self, name: &str, by: &str, fact: Fact) -> Code {
        self.append(name, by, fact).unwrap_err().code
    }

    fn list(&self, reader: &str, thread: Option<&str>, page: Page, limit: usize) -> Vec<String> {
        self.folded
            .list(&dot(reader), thread.map(id).as_ref(), page, limit)
            .unwrap()
            .into_iter()
            .map(|m| m.id.to_string())
            .collect()
    }

    fn all(&self, reader: &str) -> Vec<String> {
        self.list(reader, None, Page::Newest, 1000)
    }
}

fn entry(name: &str, by: &str, at: u64, fact: Fact) -> Entry {
    Entry {
        id: id(name),
        by: dot(by),
        at,
        fact,
    }
}

fn group(name: &str, members: &[&str]) -> Fact {
    Fact::Group {
        name: name.into(),
        description: String::new(),
        members: members.iter().map(|m| dot(m)).collect(),
    }
}

fn said(blocks: Vec<Block>, reply_to: Option<&str>) -> Fact {
    Fact::Said {
        blocks,
        reply_to: reply_to.map(id),
    }
}

fn edited(message: &str, blocks: Vec<Block>) -> Fact {
    Fact::Edited {
        message: id(message),
        blocks,
    }
}

fn recalled(message: &str) -> Fact {
    Fact::Recalled {
        message: id(message),
    }
}

fn added(members: &[&str]) -> Fact {
    Fact::Added {
        members: members.iter().map(|m| dot(m)).collect(),
    }
}

fn removed(members: &[&str]) -> Fact {
    Fact::Removed {
        members: members.iter().map(|m| dot(m)).collect(),
        gone: vec![],
    }
}

fn reacted(message: &str, emoji: &str, on: bool) -> Fact {
    Fact::Reacted {
        message: id(message),
        emoji: emoji.into(),
        on,
    }
}

#[test]
fn only_those_in_it_write_or_read() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("m1", "bo");
    for fact in [
        said(text("x"), None),
        said(text("x"), Some("m1")),
        edited("m1", text("x")),
        recalled("m1"),
        reacted("m1", "👍", true),
        added(&["cy"]),
    ] {
        assert_eq!(log.refused("x", "cy", fact), Code::NotFound);
    }
    let cy = dot("cy");
    let conversation = &log.folded;
    assert_eq!(
        conversation.message(&cy, &id("m1")).unwrap_err().code,
        Code::NotFound
    );
    assert_eq!(
        conversation
            .list(&cy, None, Page::Newest, 9)
            .unwrap_err()
            .code,
        Code::NotFound
    );
    assert_eq!(
        conversation.unread(&cy, 0).unwrap_err().code,
        Code::NotFound
    );
    assert!(!conversation.sees(&cy, 1));
    assert_eq!(log.all("ana"), ["m1"]);
}

#[test]
fn a_direct_conversation_stays_between_two() {
    let mut log = Log::begin("ana", Fact::Direct { with: dot("bo") });
    log.say("m1", "ana");
    log.say("m2", "bo");
    assert_eq!(log.refused("a", "ana", added(&["cy"])), Code::Direct);
    assert_eq!(log.refused("r", "ana", removed(&["ana"])), Code::Direct);
    assert_eq!(log.folded.members().len(), 2);
    assert!(log.folded.group().is_none());

    // With oneself: notes to keep.
    let mut own = Log::begin("ana", Fact::Direct { with: dot("ana") });
    own.say("n1", "ana");
    assert_eq!(own.folded.members().len(), 1);
}

#[test]
fn a_conversation_begins_first_and_once() {
    let early = entry("m", "ana", 1, said(text("hi"), None));
    assert!(Conversation::begin(1, &early).is_err());
    let mut log = Log::group("ana", &[]);
    assert_eq!(log.refused("g", "ana", group("again", &[])), Code::Conflict);
    assert_eq!(log.folded.group().unwrap().name, "home");
}

#[test]
fn someone_added_sees_it_from_there_on() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("before", "ana");
    log.append("a1", "bo", added(&["cy", "bo"])).unwrap();
    log.say("after", "ana");
    assert_eq!(log.all("bo"), ["before", "after"]);
    assert_eq!(log.all("cy"), ["after"]);
    assert_eq!(log.list("cy", None, Page::After(0), 9), ["after"]);
    assert_eq!(log.list("cy", None, Page::Before(4), 9), [""; 0]);
    assert_eq!(log.list("cy", None, Page::Before(1), 9), [""; 0]);
    assert_eq!(log.folded.unread(&dot("cy"), 0).unwrap(), 1);
    // Nor can they answer it, which would tell them it is there.
    assert_eq!(
        log.reply("r", "cy", "before").unwrap_err().code,
        Code::NotFound
    );
    // Added again: they see no less, and no more.
    log.append("a2", "ana", added(&["cy"])).unwrap();
    assert_eq!(log.all("cy"), ["after"]);
}

#[test]
fn anyone_leaves_and_the_keeper_takes_others_out() {
    let mut log = Log::group("cy", &["ana", "bo", "di"]);
    assert_eq!(log.folded.keeper(), Some(&dot("cy")));
    assert_eq!(log.refused("r1", "ana", removed(&["bo"])), Code::NotKeeper);
    assert_eq!(
        log.refused("r2", "ana", removed(&["ana", "cy"])),
        Code::NotKeeper
    );
    log.say("m1", "di");
    log.append("r3", "cy", removed(&["di"])).unwrap();
    assert_eq!(
        log.refused("x", "di", said(text("x"), None)),
        Code::NotFound
    );
    assert!(!log.folded.sees(&dot("di"), log.folded.newest()));
    assert_eq!(log.all("ana"), ["m1"], "what they said stays");

    // The maker leaves: the first by id of those there from the start.
    log.append("r4", "cy", removed(&["cy"])).unwrap();
    assert_eq!(log.folded.keeper(), Some(&dot("ana")));
    log.append("a", "bo", added(&["cy", "di"])).unwrap();
    assert_eq!(log.all("di"), [""; 0], "back, they see it from there on");
    log.append("r5", "ana", removed(&["ana"])).unwrap();
    assert_eq!(log.folded.keeper(), Some(&dot("bo")), "there the longest");
    log.append("r6", "bo", removed(&["bo", "nobody"])).unwrap();
    assert_eq!(log.folded.keeper(), Some(&dot("cy")), "its maker, again");
    log.append("r7", "cy", removed(&["cy", "di"])).unwrap();
    assert_eq!(log.folded.keeper(), None);
}

#[test]
fn anyone_takes_out_those_who_are_gone() {
    let mut log = Log::group("ana", &["bo", "cy"]);
    let gone = Fact::Removed {
        members: vec![dot("ana")],
        gone: vec![dot("ana")],
    };
    // bo was added by someone else in between: nobody said that they are.
    let both = Fact::Removed {
        members: vec![dot("ana"), dot("bo")],
        gone: vec![dot("ana")],
    };
    assert_eq!(log.refused("r0", "cy", both), Code::NotKeeper);
    assert_eq!(log.refused("r", "di", gone.clone()), Code::NotFound);
    log.append("r1", "cy", gone).unwrap();
    assert_eq!(log.folded.keeper(), Some(&dot("bo")));
}

#[test]
fn a_tree_of_replies_is_one_thread() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("root", "ana");
    log.say("other", "ana");
    log.reply("r1", "bo", "root").unwrap();
    log.reply("r2", "ana", "r1").unwrap();
    log.reply("r3", "bo", "root").unwrap();
    let ana = dot("ana");
    for (message, to) in [("r1", "root"), ("r2", "r1"), ("r3", "root")] {
        let message = log.folded.message(&ana, &id(message)).unwrap();
        assert_eq!(message.thread, Some(id("root")));
        assert_eq!(message.reply_to, Some(id(to)));
    }
    assert_eq!(
        log.list("bo", Some("root"), Page::Newest, 9),
        ["root", "r1", "r2", "r3"]
    );
    assert_eq!(log.list("bo", Some("root"), Page::Newest, 2), ["r2", "r3"]);
    assert_eq!(log.list("bo", Some("root"), Page::After(4), 1), ["r2"]);
    assert_eq!(log.list("bo", Some("other"), Page::Newest, 9), [""; 0]);
    let none = log
        .folded
        .list(&ana, Some(&id("nothing")), Page::Newest, 9)
        .unwrap_err();
    assert_eq!(none.code, Code::NotFound);
    assert_eq!(
        log.reply("r4", "bo", "nothing").unwrap_err().code,
        Code::NotFound
    );
}

#[test]
fn who_joined_later_is_not_told_of_what_was_before() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("root", "ana");
    log.append("a", "ana", added(&["cy"])).unwrap();
    log.reply("r1", "bo", "root").unwrap();
    log.reply("r2", "ana", "r1").unwrap();
    log.reply("r3", "bo", "root").unwrap();
    let seen = |reader: &str, message: &str| {
        let (reader, conversation) = (dot(reader), &log.folded);
        let message = conversation.message(&reader, &id(message)).unwrap();
        let answers = conversation.answers(&reader, message);
        let thread = conversation.thread(&reader, message);
        (answers.map(|m| m.as_str()), thread.map(|m| m.as_str()))
    };
    assert_eq!(seen("bo", "root"), (None, None));
    assert_eq!(seen("bo", "r1"), (Some("root"), Some("root")));
    assert_eq!(seen("bo", "r3"), (Some("root"), Some("root")));
    assert_eq!(seen("cy", "r1"), (None, None));
    assert_eq!(seen("cy", "r2"), (Some("r1"), Some("r1")));
    assert_eq!(seen("cy", "r3"), (None, Some("r1")));
    let thread = |reader, of| log.list(reader, Some(of), Page::Newest, 9);
    assert_eq!(thread("cy", "r1"), ["r1", "r2", "r3"]);
    assert_eq!(thread("bo", "root"), ["root", "r1", "r2", "r3"]);
    let hidden = log
        .folded
        .list(&dot("cy"), Some(&id("root")), Page::Newest, 9);
    assert_eq!(hidden.unwrap_err().code, Code::NotFound);
}

#[test]
fn only_its_writer_edits_a_message_and_so_often() {
    let mut log = Log::group("ana", &["bo"]);
    let first = log.say("m1", "ana");
    assert_eq!(
        log.refused("e", "bo", edited("m1", text("x"))),
        Code::NotYours
    );
    let ana = dot("ana");
    let mut last = first;
    for n in 0..MAX_EDITS {
        last = log
            .append(&format!("e{n}"), "ana", edited("m1", mention("bo")))
            .unwrap();
    }
    assert_eq!(
        log.refused("more", "ana", edited("m1", text("x"))),
        Code::TooManyEdits
    );
    let message = log.folded.message(&ana, &id("m1")).unwrap();
    assert_eq!(message.number, first, "it stays where it was said");
    assert_eq!(message.words, Some(last));
    assert_eq!(message.rest().edits, MAX_EDITS);
    assert_eq!(message.rest().edited_at, Some(last));
    assert_eq!(message.rest().mentions.dots, [dot("bo")]);
}

#[test]
fn a_recall_leaves_the_message_and_takes_its_words() {
    let mut log = Log::group("ana", &["bo"]);
    log.append("m1", "ana", said(mention("bo"), None)).unwrap();
    assert_eq!(log.refused("x", "bo", recalled("m1")), Code::NotYours);
    assert_eq!(log.folded.unread(&dot("bo"), 0).unwrap(), 1);
    log.append("c", "ana", recalled("m1")).unwrap();

    let message = log.folded.message(&dot("bo"), &id("m1")).unwrap();
    assert!(message.recalled());
    assert!(message.rest().mentions.dots.is_empty());
    assert_eq!(log.all("bo"), ["m1"]);
    assert_eq!(log.folded.unread(&dot("bo"), 0).unwrap(), 0);
    assert_eq!(log.refused("c2", "ana", recalled("m1")), Code::Recalled);
    log.reply("r", "bo", "m1").unwrap();
}

#[test]
fn a_reaction_is_there_once_until_it_is_taken_back() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("m", "ana");
    let reactions = |log: &Log| -> Vec<(String, Vec<Dot>)> {
        let message = log.folded.message(&dot("bo"), &id("m")).unwrap();
        let of = message.rest().reactions.iter();
        of.map(|r| (r.emoji.clone(), r.by.clone())).collect()
    };
    // Two servers may both write the same one: the second changes nothing.
    for (n, (by, emoji, on)) in [
        ("bo", "👍", true),
        ("bo", "👍", true),
        ("ana", "🎉", true),
        ("ana", "👍", true),
        ("bo", "👍", false),
        ("bo", "👍", false),
        ("bo", "🍚", false),
    ]
    .into_iter()
    .enumerate()
    {
        log.append(&format!("r{n}"), by, reacted("m", emoji, on))
            .unwrap();
    }
    let ana = || vec![dot("ana")];
    assert_eq!(
        reactions(&log),
        [("👍".into(), ana()), ("🎉".into(), ana())]
    );
    assert_eq!(
        log.refused("x", "bo", reacted("m", "a b", true)),
        Code::BadContent
    );
    for n in 2..MAX_REACTIONS {
        let one = reacted("m", &format!("e{n}"), true);
        log.append(&format!("e{n}"), "bo", one).unwrap();
    }
    assert_eq!(
        log.refused("y", "bo", reacted("m", "new", true)),
        Code::TooManyReactions
    );
    log.append("z", "bo", reacted("m", "👍", true)).unwrap();
    log.append("off", "ana", reacted("m", "🎉", false)).unwrap();
    log.append("on", "bo", reacted("m", "new", true)).unwrap();

    log.append("c", "ana", recalled("m")).unwrap();
    assert_eq!(reactions(&log), []);
    assert_eq!(
        log.refused("late", "bo", reacted("m", "👍", true)),
        Code::Recalled
    );
}

#[test]
fn an_edit_a_recall_overtook_is_left_out_by_everyone() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("m1", "ana");
    // The edit was allowed when it was sent.
    let edit = entry("e", "ana", 0, edited("m1", text("late")));
    log.folded.check(&edit).unwrap();
    log.append("c", "ana", recalled("m1")).unwrap();
    assert_eq!(
        log.append("e", "ana", edit.fact).unwrap_err().code,
        Code::Recalled
    );
    log.say("m2", "bo");
    assert_eq!(log.folded.newest(), 5);

    // Folded again from the start, as a server does that restarts.
    let mut again = Conversation::begin(1, &log.entries[0]).unwrap();
    for (n, entry) in log.entries.iter().enumerate().skip(1) {
        let _ = again.apply(n as u64 + 1, entry);
    }
    assert_eq!(again, log.folded);
    assert!(again.message(&dot("bo"), &id("m1")).unwrap().recalled());
}

#[test]
fn a_name_is_one_entrys() {
    let mut log = Log::group("ana", &["bo"]);
    log.say("m1", "ana");
    log.append("x", "bo", reacted("m1", "👍", true)).unwrap();
    // Not a message's after it was a reaction's, nor the other way round.
    assert_eq!(
        log.refused("x", "ana", said(text("hi"), None)),
        Code::Conflict
    );
    assert_eq!(
        log.refused("m1", "bo", reacted("m1", "👍", false)),
        Code::Conflict
    );
    assert_eq!(log.refused("m1", "ana", recalled("m1")), Code::Conflict);
    assert_eq!(log.all("bo"), ["m1"]);
    assert_eq!(log.folded.written(&id("x")).unwrap().number, 3);
    assert_eq!(log.folded.written(&id("x")).unwrap().refused, None);
}

#[test]
fn a_mention_is_of_someone_there() {
    let mut log = Log::group("ana", &["bo"]);
    assert_eq!(
        log.refused("m", "ana", said(mention("cy"), None)),
        Code::BadContent
    );
    log.append("a", "ana", added(&["cy"])).unwrap();
    log.append("m1", "ana", said(mention("cy"), None)).unwrap();
}

#[test]
fn pages_meet_and_leave_nothing_out() {
    let mut log = Log::group("ana", &["bo"]);
    let names: Vec<String> = (0..10).map(|n| format!("m{n}")).collect();
    for (n, name) in names.iter().enumerate() {
        log.say(name, "ana");
        // Entries that are no messages lie between, and take numbers too.
        log.append(&format!("a{n}"), "ana", added(&["bo"])).unwrap();
    }
    let number = |name: &str| log.folded.message(&dot("bo"), &id(name)).unwrap().number;
    let mut back = log.list("bo", None, Page::Newest, 3);
    assert_eq!(back, names[7..]);
    loop {
        let page = log.list("bo", None, Page::Before(number(&back[0])), 3);
        if page.is_empty() {
            break;
        }
        back.splice(0..0, page);
    }
    assert_eq!(back, names);

    let mut on = Vec::new();
    let mut after = 0;
    loop {
        let page = log.list("bo", None, Page::After(after), 4);
        let Some(last) = page.last() else { break };
        after = number(last);
        on.extend(page);
    }
    assert_eq!(on, names);
    assert_eq!(log.list("bo", None, Page::After(u64::MAX), 4), [""; 0]);
}

#[test]
fn unread_is_what_others_said_since() {
    let mut log = Log::group("ana", &["bo"]);
    let first = log.say("m1", "ana");
    log.say("m2", "bo");
    log.say("m3", "ana");
    let unread = |reader: &str, read| log.folded.unread(&dot(reader), read).unwrap();
    assert_eq!(unread("bo", 0), 2);
    assert_eq!(unread("bo", first), 1);
    assert_eq!(unread("ana", 0), 1);
    assert_eq!(unread("bo", u64::MAX), 0);
    assert_eq!(log.folded.last(&dot("bo")).unwrap().unwrap().id, id("m3"));
}

#[test]
fn unread_is_counted_so_far() {
    let mut log = Log::group("ana", &["bo", "cy"]);
    let first = log.say("m0", "ana");
    for n in 1..=MAX_UNREAD {
        log.say(&format!("m{n}"), "ana");
    }
    let unread = |log: &Log, read| log.folded.unread(&dot("bo"), read).unwrap();
    assert_eq!(unread(&log, 0), MAX_UNREAD);
    assert_eq!(unread(&log, first), MAX_UNREAD);
    assert_eq!(unread(&log, first + 1), MAX_UNREAD - 1);
    // What does not count makes room for what does.
    log.append("back", "ana", recalled("m1")).unwrap();
    assert_eq!(unread(&log, first), MAX_UNREAD - 1);
    assert_eq!(unread(&log, 0), MAX_UNREAD);
    assert_eq!(unread(&log, u64::MAX), 0);
}

#[test]
fn a_conversation_has_so_many_members() {
    let many: Vec<String> = (1..MAX_MEMBERS).map(|n| format!("d{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut log = Log::group("ana", &many);
    assert_eq!(log.folded.members().len(), MAX_MEMBERS);
    // Those there already count once.
    log.append("a", "ana", added(&["d1", "ana"])).unwrap();
    assert_eq!(
        log.refused("b", "ana", added(&["one-more"])),
        Code::TooManyMembers
    );
}

#[test]
fn a_group_is_named() {
    for name in ["", " ", "a\nb", &"x".repeat(101)] {
        let first = entry("g", "ana", 1, group(name, &[]));
        assert_eq!(
            Conversation::begin(1, &first).unwrap_err().code,
            Code::BadContent
        );
    }
    let first = entry("g", "ana", 1, group(&"家".repeat(100), &[]));
    Conversation::begin(1, &first).unwrap();
}

#[test]
fn a_retry_is_the_same_entry_whenever_it_comes() {
    let first = entry("m", "ana", 1, said(text("hi"), None));
    let again = entry("m", "ana", 9, said(text("hi"), None));
    assert!(first.same(&again));
    assert!(!first.same(&entry("m", "bo", 1, said(text("hi"), None))));
    assert!(!first.same(&entry("m", "ana", 1, said(text("ho"), None))));
}

#[test]
fn an_entry_reads_back_as_it_was_written() {
    for (fact, json) in [
        (
            Fact::Direct { with: dot("bo") },
            r#"{"id":"m","by":"ana","at":1,"fact":{"fact":"direct","with":"bo"}}"#,
        ),
        (
            said(text("hi"), Some("m0")),
            r#"{"id":"m","by":"ana","at":1,"fact":{"fact":"said","blocks":[{"type":"text","text":"hi"}],"reply_to":"m0"}}"#,
        ),
        (
            recalled("m0"),
            r#"{"id":"m","by":"ana","at":1,"fact":{"fact":"recalled","message":"m0"}}"#,
        ),
        (
            reacted("m0", "👍", true),
            r#"{"id":"m","by":"ana","at":1,"fact":{"fact":"reacted","message":"m0","emoji":"👍","on":true}}"#,
        ),
        (
            removed(&["bo"]),
            r#"{"id":"m","by":"ana","at":1,"fact":{"fact":"removed","members":["bo"]}}"#,
        ),
    ] {
        let entry = entry("m", "ana", 1, fact);
        assert_eq!(serde_json::to_string(&entry).unwrap(), json);
        assert_eq!(serde_json::from_str::<Entry>(json).unwrap(), entry);
    }
}
