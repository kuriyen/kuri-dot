# kuri-dot — every account a dot, and chat the lines between them

A home's people and its agents are dots. Each dot is an account: who it is,
the devices it signs in from, and who it may reach. Chat is what connects
dots, one to one or in groups, and an agent talks there as any other dot does.

kuri-dot is part of [Kuriyen](https://github.com/kuriyen). Its traffic goes
over [Kuri Link](https://github.com/kuriyen/kuri-link).

> **Status:** the household is here, in `server/`: kept in an embedded
> SQLite file behind an interface of its own, and served as the Kuri Link
> app `dot`. Chat between the home's people is here too, served as the app
> `chat`, and the home's agents talk there too, with pictures and files.
> The calendars of them all are served as the app `calendar`, and their
> notes as `note`.
> kuri-dot has no pages of its own: those are the Kuri app's.

## The household

Who lives in the home, who among them is under age and who is an owner,
their devices and the services each may use: the household is account data,
and kuri-dot is where it is kept. Every service learns it from the claims
the home's gateway puts on each request, and the gateway's copy is filled
from kuri-dot, never the other way round.

It is a numbered log of changes: a person added or removed, said to be a
minor or an owner, called something; an agent added or removed; a pairing
ticket issued or withdrawn; a device paired or removed; a service added,
removed, given to a person or taken back. Each change is checked against the
household as the log says so far, and the rules are kuri-dot's, so the
household reads the same to whoever folds it:

- A name once given to someone is never given again.
- Every change says every claim: a person is added with `minor` and
  `owner` both, never a default.
- An agent is one adult's, and shares the names with the people: a name
  given to either is never given again. It goes with its person. A minor
  has no agent and no helper, and no change gives them one.
- A program that acts for someone is paired from a ticket with the role
  `agent` and a name: as an agent of theirs, or, under a name the household
  never gave, as a helper. A helper is no one here and has no place in chat,
  and each person may have one of the same name. No one is given a name while
  it is a helper's, so none becomes an agent without being paired again.
- What someone is called (`display`) may change, and two may be called the
  same. An account outside the home is at most one person's.
- An owner is an adult. Once there is anyone, there is an owner: the first
  person is one, and the last cannot be removed or stop being one.
- A device is paired from a ticket written first, for one person and one
  role, and the ticket pairs one device.
- Removing a person takes their agents, their devices, their tickets and
  what they were given; their name stays used. Removing an agent takes what
  is paired as it, and saying that someone is a minor takes their helpers: a
  device may be gone from `household.state` without a change that names it.
- `set_agents`, which once let a minor reach agents, is refused. A log that
  has one still reads, and it changes nothing there.

Only the home's setup service reads and writes it: a request whose claims
are the service `setup`'s and name no person. Every device, a person's
included, is refused with `not_setup`.

| Method | Arguments | Answer |
|---|---|---|
| `household.write` | `after`, the newest number known; `change` | `number`, the change's |
| `household.read` | `after`; `limit`, at most 500 | `newest`, and the `entries` after `after` |
| `household.state` | none | `number`, and the `household` folded up to it |

A write after a number that is no longer the newest is refused with `moved`,
unless it is the very change written after that number, which answers with
the number it was given: setup retries a write it never heard back from. A
refused change takes no number. A fault's message is `<code>: <detail>`;
`server/src/fault.rs` lists the codes.

## Chat

`chat/` is chat itself, a crate that knows neither the household nor Kuri
Link: its contract (`chat/src/api.rs`), its rules
(`chat/src/conversation.rs`), and what it asks of whoever serves it, which
is to say who is asking, whom they may reach, and to keep the logs and the
files.
`server/` serves it to a home.

A conversation is a numbered log, only ever appended to. An edit, a recall
and a new member are later entries, and everything shown is worked out from
the log.

- A direct conversation is between two dots, one for each pair. A group has
  up to 500.
- Someone added to a group sees it from there on. To anyone not in it, a
  conversation is not found.
- Anyone leaves a group. Its keeper takes others out: whoever made it, or
  once they have left, whoever has been in it the longest. Someone removed
  from the household is taken out by anyone in the group.
- A minor is in no conversation with an agent. Where one has both even so,
  as when someone in it is said to be a minor afterwards, neither says
  anything more there until one of the two is out of it. The others in a
  group go on, and what was said is still there to read.
- Replies make a tree, and a tree is one thread, named by its first message.
- A message is edited, up to 20 times, or recalled by whoever wrote it. The
  log keeps what it said before; no answer shows it.
- Anyone in a conversation reacts to its messages, with up to 20 different
  emoji to one message.
- A message is a list of blocks: text, code, a mention, a link, a file.
- Whoever writes picks the id of what they write, at random. Sent again
  under the same id, it is written once.

Only the home's people and agents may use it. A person does from the app or
its page: a request whose claims name a person, the role `app` or `page`, and
the household, which must still have them. A preview page may call nothing
here, not even what only reads.

Once the household says which services the home runs, chat is one of them,
under the name `chat`: owners have it, and those who were given it, and the
agents of both. To the others whoever has not is not there. They are not
named, nobody adds them or says anything to them, and what was said before is
still there to read. Until the household names its first service, as in a home
set up by hand, everyone has it. Once the last one is removed, nobody has.

An agent is a program paired with the gateway as one (`pair agent NAME
--person WHO --app chat`), on any machine, and the household must have it as
that person's. It talks as itself: it sees only the conversations it is in,
and none of its person's.

| Method | What it does |
|---|---|
| `chat.people` | who the asker is, who else is in the household, and the agents they may reach, each with what they are called |
| `chat.direct` | the direct conversation with someone, begun if there is none |
| `chat.group`, `chat.add` | makes a group; adds people to one |
| `chat.remove` | leaves a group, or takes others out of it |
| `chat.list`, `chat.get` | the asker's conversations, last active first; one of them |
| `chat.messages` | a page of a conversation, or of one thread |
| `chat.say`, `chat.edit`, `chat.recall` | says something, changes it, takes it back |
| `chat.react` | reacts to a message with an emoji, or no longer does |
| `chat.read` | notes how far the asker has read |
| `chat.changes` | the messages said, edited, recalled or reacted to in a conversation since a place in it |
| `chat.follow` | opened, not called: tells which conversations change, as they do |
| `chat.upload`, `chat.download` | opened, not called: sends a file to a conversation; fetches one a message has |
| `chat.forget` | setup's alone: someone may no longer use chat, by the change numbered `number` |

`chat.forget` takes `person` and `number`, and answers with an empty map. It
takes the person and their agents out of every group, and with them whoever
the household has no longer, and ends what they follow. What they said stays,
and so do their direct conversations: those are the others' as well. Given
chat back, they are in a group again once someone adds them. Who has chat now
is what counts: for someone who has, as when it comes late, it does nothing,
and asking it twice is as asking once.

### Files

A file goes to its conversation first and into a message second:
1. Open `chat.upload` with the conversation and the file's size, at most
   1 GiB. Send the bytes and end your side. The answer is one CBOR value:
   the file's id, which is the SHA-256 of its bytes, or why it is not kept.
2. Say it, with `chat.say`, in a `file` block: that id and size, its name,
   its media type, and for a picture or a film how many pixels it has. A
   picture may have a preview of up to 256 KiB, sent the same way before it,
   for whoever is on a slow line.

Whoever sees the message fetches the file with `chat.download`, from any byte
on. A stream that was cut off may end as if it were whole, so count the bytes
against the size, and ask for the rest from where they stopped.

- Six files at once for one person and 24 in the home, sent and fetched
  together. One more is `too_many_streams`: ask again when another is done.
- Files leave 1 GiB of the disk free. One that would not is refused with
  `no_room`; messages without a file are still taken.
- A name or a type is what the sender says. Show a file by them; do not run
  or open anything for them.
- A file no message has is removed after a day or two: one that was never
  said, or whose message was recalled, or edited to be without it. Saying it
  then is `no_file`: send it again.

### Following

`chat.follow` is a Kuri Link stream of events, each a frame of 4 bytes of
length, big-endian, and then CBOR (`Event` in `chat/src/api.rs`): `ready`,
then a `conversation` whenever one of the asker's changes, as it is now,
`left` when they are out of one, and a `heartbeat` every 20 seconds.

To keep up with everything:
1. Open `chat.follow`, and after `ready` read `chat.list`, and `chat.get`
   and `chat.messages` of what is shown. Keep each conversation's `place`
   from before its messages were read.
2. When a `conversation` comes whose `place` is not the one kept, ask for
   `chat.changes` after the one kept, until there is no `more`. A message
   that comes again takes the place of the one before.
3. Every stream ends after a minute. Open the next one with the last
   event's `cursor`. The same after a lost connection, however long it was:
   each conversation that changed is told of once.
4. `resume_expired` means that the logs were put back from a copy older than
   the cursor: read everything again.
5. An `end` event has the reason in it. After `too_many_streams`, more than
   12 open for one person, or 64 in the home, wait until someone looks. Those
   of `calendar.follow` and `note.follow` count too.

A stream is that short because a device is admitted when it opens one: a
device that was unpaired hears for a minute more at most.

A cursor counts every change to the home's chat. Whoever takes one apart
learns how much is written in the home, and not where or by whom.

A fault's message is `<code>: <detail>`, as the household's is;
`chat/src/fault.rs` lists the codes.

## Calendars

`calendar/` is calendars themselves, a crate that knows no more of its host
than chat does: its contract (`calendar/src/api.rs`), its rules
(`calendar/src/calendar.rs`), and when things are (`calendar/src/when.rs`).
`server/` serves it to a home, to whom it serves chat, under the service
`calendar`: whoever pairs a phone or an agent names that app as well.

A minor and an agent do not invite one another, share with one another or see
that the other is busy. Nor do they meet on anyone else's calendar, which may
be shared with both: neither invites the other there or sees anything of an
event the other ever had a hand in, but that the calendar's owner is busy;
and neither is told that the other is invited, nor changes what they are
invited to. Of someone who was removed the household does not say what they
were: a minor and an agent see what they wrote on their own calendar and
where they are invited, and not elsewhere.

- Everyone has a calendar of their own from the start, and may make up to 100
  more. Those they can reach see when it is busy, and not with what, until
  its owner says otherwise.
- A calendar is shared with someone, or with everyone its owner can reach: to
  see when it is busy, to read, to write, or to manage. What is private on it
  shows as busy to whoever only reads.
- An event is at a time of day in a time zone, or on whole days. It repeats
  every so many days, weeks, months or years, and one of its times, or all
  from one on, may be changed or called off.
- Whoever is invited has it on their own calendar, sees who else is, and
  answers for themselves, once for all or for one time. If the time changes
  they answer again.
- Whoever changes an event says which version of it they saw. If someone was
  before them, they are refused with `changed` and read it again.
- What someone called whom the home has no longer is there for nobody. A host
  that is no home may say that it stands (`Directory::left`): whoever is
  invited then sees it, and that its organiser is gone, until the host hands
  it to someone who organises it from then on (`Calendars::hand_over`), or
  calls it off (`Calendars::clear`). The calendars that they made go with it,
  and are there for nobody until then. What was only on the calendar of who
  is gone is not handed over or told of.
- The time zones are built into the program. When a country changes its
  clocks, a newer kuri-dot is right about it.
- kuri-dot reminds nobody: the app has the times it shows, and their
  reminders.

| Method | What it does |
|---|---|
| `calendar.people` | whom the asker may invite and share with, as `chat.people` says it |
| `calendar.list`, `calendar.look` | the calendars the asker sees, or some people's own; one, with whom it is shared |
| `calendar.make`, `calendar.name`, `calendar.delete` | makes a calendar, calls it something else, does away with it |
| `calendar.share` | says what someone, or everyone, may do with one |
| `calendar.between` | what is on, on up to 100 days |
| `calendar.busy` | when some people are busy, on up to 35 days |
| `calendar.get` | an event, or one time of it, with who comes |
| `calendar.add`, `calendar.change`, `calendar.cancel` | puts an event on a calendar, changes it, calls it off |
| `calendar.answer` | the asker comes, or does not |
| `calendar.follow` | opened, not called: tells which calendars to read again, as they change |

`calendar.follow` is a stream as `chat.follow` is, with events of its own:
`ready`, then `changed` with the calendars on which something is not as it
was, and whether the list of them is, and a `heartbeat`. To keep up, read
what is shown after `ready`, and again what a `changed` names. It says
nothing of what happened, so no one is away too long.

## Notes

`note/` is notes themselves, a crate that knows no more of its host than chat
does: its contract (`note/src/api.rs`) and its rules (`note/src/note.rs`).
`server/` serves it to a home, to whom it serves chat, under the service
`note`: whoever pairs a phone or an agent names that app as well.

- A note is text, or a list of things to do. It has a title, and stays what it
  was made as.
- Only who made it sees it, until they share it with someone of the home by
  name. Whoever has it shared with them changes it, adds to it and ticks it as
  its owner does. Only the owner shares it on, takes others out of it and
  deletes it; anyone else may leave it. Nothing of it goes outside the home.
- An item of a list is one thing to do, and says who ticked it, and when. Two
  who tick, add, move and remove items at the same time are both heard: ticked
  by two, an item is ticked by who was first.
- Whoever changes a text, or what an item says, says which version of it they
  saw. If someone was before them, they are refused with `changed`, read it
  again and decide again, so that nobody's words are lost unseen.
- A minor and an agent have no note together. One is not shared with either
  if the other has it or ever wrote in it, or if someone did whom the
  household has no longer, for it does not say what they were. If someone who
  has a note with an agent is said to be a minor afterwards, neither sees it
  until one of them is out of it, nor after that what the other wrote.
- A note of someone the home has no longer stays with those they shared it
  with. They go on with it, and nobody shares it on or deletes it.
- A note holds up to 256 KiB of text, a list up to 500 items of up to 500
  characters. Everyone may make up to 2,000 notes.
- The log keeps what a note said before, and a deleted one; no answer shows
  them. An app that saves while someone writes does so when they pause and
  not at every letter: each time, all of the text is kept. A page of 5 KB saved
  twenty times a day comes to 36 MB in a year.

| Method | What it does |
|---|---|
| `note.people` | whom the asker may share with, as `chat.people` says it |
| `note.list`, `note.get` | the asker's notes in short, last changed first; all of one |
| `note.make`, `note.title`, `note.delete` | makes a note, calls it something else, does away with it |
| `note.write` | changes a note's text |
| `note.add`, `note.remove`, `note.move` | puts items on a list, takes them off, puts one elsewhere |
| `note.reword`, `note.tick` | changes what an item says; says that some are done, or are not after all |
| `note.share`, `note.unshare` | shares a note with someone; takes them out of it, or leaves it |
| `note.follow` | opened, not called: tells which notes to read again, as they change |

Whatever changes a note is answered with the note as it is then. An item that
was removed may be put back, by adding it again under the id it had.
`note.follow` is as `calendar.follow` is: a `changed` names the notes that are
not as they were, and says whether the list of them is.

## Writing a client

`samples/chat/` holds what chat is asked and what it answers, and
`samples/calendar/` and `samples/note/` the same of calendars and of notes,
byte for byte, one CBOR value in a file: `<method>.args.cbor` and `<method>.reply.cbor`, with
one more word in the name where a method has several.
`follow.event.<kind>.cbor` is one event and `follow.stream.bin` a stream as it
comes, frames and all; `faults.cbor` is a refusal of every code; `later.…` is
what a newer kuri-dot might answer. A test records them from an app that
runs, and fails when they are no longer what it says. Compare values and not
bytes: the order of a map's keys is no promise.

The app on a phone and the kuri-dot at home are not updated on the same day.
So, from the first tagged release on:

- **What they answer only grows.** A client may meet a field, a kind of
  event, a type of block, a kind of note or a fault's code that it does not
  know. It passes over the field or the event. In place of the block or the
  note it shows that there is something it cannot show, and it does not edit
  that message, which would lose the block. The code is a refusal like any
  other.
- **What they are asked is read whole or refused.** A kuri-dot that does not
  know an argument, or a block in a message, does not leave it out: what was
  said would not be what was meant. So whatever cannot do without something
  new is a new method, and a client that is told there is no such method does
  without it.
- **Nothing is renamed, taken away or given another meaning.** What has to
  change like that comes as new methods, as `chat2.…`, beside the old ones in
  the same app and over the same logs, so that a device paired for the app is
  not paired again. The old ones go in a later release, which says so.

## Running it

```
kuri-dot STATE
```

STATE is a folder kuri-dot keeps everything in: the household's log
(`household.sqlite`), chat's (`chat.sqlite`), the calendars'
(`calendar.sqlite`), the notes' (`note.sqlite`), the files in chat (`files/`),
its key, and the gateway's address. Whoever copies it copies `chat.sqlite`
before `files/`, so that no message in the copy is without its file. It pairs with the gateway once, from a back-end ticket left in STATE
as `gateway.ticket`, which it removes; from then on it finds the gateway by
the address it kept.

STATE is open to its own user alone (0700), and set so at every start. If it
is not there it is made, and so are the folders above it that are missing,
each 0700 as well.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in this work,
as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.
