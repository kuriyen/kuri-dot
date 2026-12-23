//! kuri-dot as the Kuri Link app `dot`.
//!
//! **Who.** The household is read and written by setup alone: a request
//! whose claims are a service's, `{"service": "setup", ...}`, and name no
//! person. The gateway puts them on the requests of setup's own client
//! pairing; a device's requests carry a person and are refused, whoever
//! the person is. No name in a request's arguments is ever read as the
//! caller.
//!
//! **Methods.**
//! - `household.write {after, change}` → `{number}`: writes `change` as the
//!   entry after `after`, which must be the newest. Writing the same change
//!   after the same number again answers with the number it was given, so
//!   setup can retry a write it never heard back from. Any other write
//!   after a number that is no longer the newest is refused with `moved`.
//! - `household.read {after, limit?}` → `{newest, entries}`: the entries
//!   after `after`, oldest first, at most `limit` and never more than
//!   [`MAX_READ`].
//! - `household.state {}` → `{number, household}`: the household as the
//!   log says up to its newest number.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use kuri_link::{AppError, BoxFuture, Caller, Service, Value, to_value};
use serde::{Deserialize, Serialize};

use crate::fault::{Code, Fault};
use crate::household::{Change, Household};
use crate::store::{Entry, Log, entry};

/// The Kuri Link application kuri-dot serves.
pub const APP: &str = "dot";

/// The service whose claims may read and write the household.
pub const SETUP: &str = "setup";

/// The most entries one `household.read` answers with.
pub const MAX_READ: usize = 500;

pub const WRITE: &str = "household.write";
pub const READ: &str = "household.read";
pub const STATE: &str = "household.state";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteArgs {
    /// The newest number setup knows of.
    pub after: u64,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    /// The number the change was given.
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadArgs {
    pub after: u64,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    /// The newest number when the entries were read.
    pub newest: u64,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateArgs {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The newest number, which `household` is folded up to.
    pub number: u64,
    pub household: Household,
}

/// kuri-dot, serving the household kept in its log.
pub struct Dot {
    /// The log and the household folded up to its newest number, changed
    /// together under one lock: a write checks the change against the
    /// household, appends it, and only then makes it.
    kept: Arc<Mutex<Kept>>,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

/// Who lives in the home, asked of the household as it is at that moment,
/// by the other services of this program.
#[derive(Clone)]
pub struct Residents(Arc<Mutex<Kept>>);

impl std::fmt::Debug for Residents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Residents").finish_non_exhaustive()
    }
}

impl Residents {
    /// What `look` finds in the household as it is now. Waits while a change
    /// to it is written, and holds the next one up for as long as it looks.
    pub fn look<T>(&self, look: impl FnOnce(&Household) -> T) -> T {
        look(&self.0.lock().unwrap_or_else(|p| p.into_inner()).household)
    }
}

struct Kept {
    log: Box<dyn Log>,
    newest: u64,
    household: Household,
}

impl std::fmt::Debug for Dot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dot").finish_non_exhaustive()
    }
}

impl Dot {
    /// kuri-dot over `log`, folded once from its first entry.
    ///
    /// An entry the household refuses means the log was written by
    /// something other than kuri-dot, or by a kuri-dot with other rules; it
    /// is not served from, since what it says cannot be known.
    pub fn new(log: Box<dyn Log>) -> Result<Dot, Fault> {
        let mut household = Household::default();
        let mut newest = 0;
        loop {
            let entries = log.after(newest, MAX_READ)?;
            if entries.is_empty() {
                break;
            }
            for e in entries {
                if e.number != newest + 1 {
                    return Err(Fault::new(
                        Code::Storage,
                        format!(
                            "the log's numbers have a gap: entry {} follows {newest}",
                            e.number
                        ),
                    ));
                }
                household.apply(&e.change).map_err(|fault| {
                    Fault::new(
                        Code::Storage,
                        format!(
                            "entry {} of the log is one the household refuses: {fault}",
                            e.number
                        ),
                    )
                })?;
                newest = e.number;
            }
        }
        if log.newest()? != newest {
            return Err(Fault::new(
                Code::Storage,
                "the log's numbers have a gap".to_owned(),
            ));
        }
        Ok(Dot {
            kept: Arc::new(Mutex::new(Kept {
                log,
                newest,
                household,
            })),
            clock: Box::new(now),
        })
    }

    /// The same, with `clock` for the time each entry is written at.
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Dot {
        self.clock = Box::new(clock);
        self
    }

    /// Who lives in the home, for the program's other services.
    pub fn residents(&self) -> Residents {
        Residents(self.kept.clone())
    }

    pub fn write(&self, caller: &Caller, args: WriteArgs) -> Result<Written, Fault> {
        setup(caller)?;
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let Kept {
            log,
            newest,
            household,
        } = &mut *kept;
        if args.after != *newest {
            // The same change written once already after the same number:
            // setup asking again for a write whose answer it lost.
            if args.after < *newest
                && let Some(done) = entry(log.as_ref(), args.after + 1)?
                && done.change == args.change
            {
                return Ok(Written {
                    number: done.number,
                });
            }
            return Err(Fault::new(
                Code::Moved,
                format!("the newest number is {newest}, not {}", args.after),
            ));
        }
        if let Change::SetAgents { person, .. } = &args.change {
            return Err(Fault::new(
                Code::MinorAgent,
                format!(
                    "whether {person} reaches agents is not to be said: an adult does, a minor does not"
                ),
            ));
        }
        let mut next = household.clone();
        next.apply(&args.change)?;
        let number = *newest + 1;
        log.append(&Entry {
            number,
            at: (self.clock)(),
            change: args.change,
        })?;
        *newest = number;
        *household = next;
        Ok(Written { number })
    }

    pub fn read(&self, caller: &Caller, args: ReadArgs) -> Result<Read, Fault> {
        setup(caller)?;
        let limit = args.limit.map_or(MAX_READ, |l| (l as usize).min(MAX_READ));
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        Ok(Read {
            newest: kept.newest,
            entries: kept.log.after(args.after, limit)?,
        })
    }

    pub fn state(&self, caller: &Caller) -> Result<State, Fault> {
        setup(caller)?;
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        Ok(State {
            number: kept.newest,
            household: kept.household.clone(),
        })
    }
}

impl Service for Dot {
    fn call(
        self: Arc<Self>,
        caller: Caller,
        method: String,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, AppError>> {
        Box::pin(async move {
            // Who asks is checked before what they sent is read: a device
            // is refused with `not_setup` whatever its arguments.
            setup(&caller)?;
            // Each call is a short SQLite transaction at most; it runs off
            // the async threads all the same, since a write waits on fsync.
            tokio::task::spawn_blocking(move || match method.as_str() {
                WRITE => to_value(&self.write(&caller, decode(args)?)?),
                READ => to_value(&self.read(&caller, decode(args)?)?),
                STATE => {
                    let _: StateArgs = decode(args)?;
                    to_value(&self.state(&caller)?)
                }
                _ => Err(AppError::NoSuchMethod(method)),
            })
            .await
            .map_err(|e| AppError::Failed(format!("storage: the call stopped: {e}")))?
        })
    }

    fn method_names(&self) -> Vec<String> {
        [WRITE, READ, STATE].map(str::to_owned).into()
    }
}

/// A request's arguments, read. A name, device key or ticket that breaks
/// its rule is refused with its own fault, `bad_name`; anything else that
/// does not read is Kuri Link's bad arguments.
fn decode<T: serde::de::DeserializeOwned>(args: Value) -> Result<T, AppError> {
    args.deserialized()
        .map_err(
            |ciborium::value::Error::Custom(message)| match Fault::parse(&message) {
                Some(fault) => fault.into(),
                None => AppError::BadArgs(message),
            },
        )
}

/// Refuses every caller but setup's client pairing.
fn setup(caller: &Caller) -> Result<(), Fault> {
    if is_setup(caller) {
        return Ok(());
    }
    Err(Fault::new(
        Code::NotSetup,
        "the household is read and written by setup alone",
    ))
}

/// Whether the claims are those of setup's client pairing.
pub(crate) fn is_setup(caller: &Caller) -> bool {
    let Value::Map(claims) = &caller.claims else {
        return false;
    };
    let text = |key: &str| -> Vec<&Value> {
        claims
            .iter()
            .filter(|(k, _)| matches!(k, Value::Text(k) if k == key))
            .map(|(_, v)| v)
            .collect()
    };
    let is_setup = matches!(text("service")[..], [Value::Text(s)] if s == SETUP);
    // A service's claims name no person. Claims that name one as well came
    // from something that did not follow that rule, and are not trusted.
    is_setup && text("person").is_empty()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use kuri_link::{Origin, from_value};

    use super::*;
    use crate::store::Sqlite;

    fn claims(pairs: &[(&str, &str)]) -> Caller {
        Caller {
            origin: Origin::Peer(kuri_link::NodeKey::from_bytes(&[7; 32]).public()),
            claims: Value::Map(
                pairs
                    .iter()
                    .map(|(k, v)| (Value::Text((*k).into()), Value::Text((*v).into())))
                    .collect(),
            ),
        }
    }

    fn setup_caller() -> Caller {
        claims(&[("service", "setup"), ("role", "service")])
    }

    fn add(person: &str, owner: bool) -> Change {
        Change::AddPerson {
            person: person.parse().unwrap(),
            minor: !owner,
            owner,
        }
    }

    fn dot() -> Dot {
        Dot::new(Box::new(Sqlite::in_memory()))
            .unwrap()
            .with_clock(|| 42)
    }

    fn write(dot: &Dot, after: u64, change: Change) -> Result<u64, Code> {
        dot.write(&setup_caller(), WriteArgs { after, change })
            .map(|w| w.number)
            .map_err(|f| f.code)
    }

    #[test]
    fn only_setup_reads_or_writes() {
        let dot = dot();
        let others = [
            Caller {
                origin: Origin::InProcess,
                claims: Value::Null,
            },
            claims(&[("person", "ana")]),
            claims(&[("person", "setup")]),
            claims(&[("service", "pub-drive"), ("role", "service")]),
            claims(&[("service", "setup"), ("person", "ana")]),
            claims(&[("service", "setup"), ("service", "setup")]),
        ];
        for caller in others {
            let write = dot.write(
                &caller,
                WriteArgs {
                    after: 0,
                    change: add("ana", true),
                },
            );
            assert_eq!(write.unwrap_err().code, Code::NotSetup, "{caller:?}");
            let read = dot.read(
                &caller,
                ReadArgs {
                    after: 0,
                    limit: None,
                },
            );
            assert_eq!(read.unwrap_err().code, Code::NotSetup);
            assert_eq!(dot.state(&caller).unwrap_err().code, Code::NotSetup);
        }
        assert_eq!(dot.state(&setup_caller()).unwrap().number, 0);
    }

    #[test]
    fn a_write_goes_after_the_newest_and_a_retry_is_answered_again() {
        let dot = dot();
        assert_eq!(write(&dot, 0, add("ana", true)), Ok(1));
        // The answer was lost; setup writes it again.
        assert_eq!(write(&dot, 0, add("ana", true)), Ok(1));
        // Something else after a number no longer the newest.
        assert_eq!(write(&dot, 0, add("bo", false)), Err(Code::Moved));
        assert_eq!(write(&dot, 5, add("bo", false)), Err(Code::Moved));
        assert_eq!(write(&dot, 1, add("bo", false)), Ok(2));
        // A refused change takes no number.
        assert_eq!(write(&dot, 2, add("bo", false)), Err(Code::NameUsed));
        assert_eq!(write(&dot, 2, add("cy", false)), Ok(3));

        let state = dot.state(&setup_caller()).unwrap();
        assert_eq!(state.number, 3);
        assert_eq!(state.household.persons.len(), 3);
        let read = dot
            .read(
                &setup_caller(),
                ReadArgs {
                    after: 1,
                    limit: Some(1),
                },
            )
            .unwrap();
        assert_eq!(read.newest, 3);
        assert_eq!(
            read.entries,
            [Entry {
                number: 2,
                at: 42,
                change: add("bo", false)
            }]
        );
    }

    #[test]
    fn a_restart_folds_the_same_household() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("household.sqlite");
        let before = {
            let dot = Dot::new(Box::new(Sqlite::open(&path).unwrap())).unwrap();
            write(&dot, 0, add("ana", true)).unwrap();
            write(&dot, 1, add("bo", false)).unwrap();
            write(
                &dot,
                2,
                Change::RemovePerson {
                    person: "bo".parse().unwrap(),
                },
            )
            .unwrap();
            dot.state(&setup_caller()).unwrap()
        };
        let dot = Dot::new(Box::new(Sqlite::open(&path).unwrap())).unwrap();
        assert_eq!(dot.state(&setup_caller()).unwrap(), before);
        // bo's name stays used across the restart.
        assert_eq!(write(&dot, 3, add("bo", false)), Err(Code::NameUsed));
    }

    #[test]
    fn a_log_the_household_refuses_is_not_served() {
        let mut log = Sqlite::in_memory();
        // A first person who is no owner: no kuri-dot writes that.
        log.append(&Entry {
            number: 1,
            at: 0,
            change: add("bo", false),
        })
        .unwrap();
        let fault = Dot::new(Box::new(log)).unwrap_err();
        assert_eq!(fault.code, Code::Storage);
        assert!(fault.detail.contains("entry 1"), "{}", fault.detail);
    }

    /// A log as given, gaps and all: no kuri-dot writes one, but a file can
    /// be damaged or written by something else.
    struct Given(Vec<Entry>);

    impl Log for Given {
        fn newest(&self) -> Result<u64, Fault> {
            Ok(self.0.iter().map(|e| e.number).max().unwrap_or(0))
        }

        fn append(&mut self, _: &Entry) -> Result<(), Fault> {
            unreachable!("not written to")
        }

        fn after(&self, after: u64, limit: usize) -> Result<Vec<Entry>, Fault> {
            Ok(self
                .0
                .iter()
                .filter(|e| e.number > after)
                .take(limit)
                .cloned()
                .collect())
        }
    }

    #[test]
    fn a_log_with_a_gap_is_not_served() {
        let at = |number, change| Entry {
            number,
            at: 0,
            change,
        };
        for log in [
            vec![at(1, add("ana", true)), at(3, add("cy", false))],
            vec![at(2, add("ana", true))],
        ] {
            let fault = Dot::new(Box::new(Given(log))).unwrap_err();
            assert_eq!(fault.code, Code::Storage);
            assert!(fault.detail.contains("gap"), "{}", fault.detail);
        }
    }

    #[test]
    fn a_write_after_a_number_past_the_newest_has_moved() {
        let dot = dot();
        assert_eq!(write(&dot, u64::MAX, add("ana", true)), Err(Code::Moved));
        assert_eq!(write(&dot, 1, add("ana", true)), Err(Code::Moved));
    }

    async fn fault_of(dot: &Arc<Dot>, caller: Caller, method: &str, args: Value) -> Code {
        let e = dot
            .clone()
            .call(caller, method.into(), args)
            .await
            .unwrap_err();
        let AppError::Failed(message) = &e else {
            panic!("{e:?}")
        };
        Fault::parse(message).expect("kuri-dot's fault").code
    }

    #[tokio::test]
    async fn a_device_is_refused_whatever_it_sends() {
        let dot = Arc::new(dot());
        let ana = || claims(&[("person", "ana")]);
        for method in [WRITE, READ, STATE, "household.drop"] {
            for args in [Value::Null, Value::Map(vec![]), Value::Integer(1.into())] {
                let code = fault_of(&dot, ana(), method, args).await;
                assert_eq!(code, Code::NotSetup, "{method}");
            }
        }
    }

    #[tokio::test]
    async fn a_bad_name_is_refused_as_one() {
        let dot = Arc::new(dot());
        for json in [
            serde_json::json!({"after": 0, "change":
                {"change": "add_person", "person": "Ana", "minor": false, "owner": true}}),
            serde_json::json!({"after": 0, "change":
                {"change": "remove_device", "device": "not-a-key"}}),
            serde_json::json!({"after": 0, "change":
                {"change": "withdraw_ticket", "ticket": "a ticket"}}),
        ] {
            let args = Value::serialized(&json).unwrap();
            assert_eq!(
                fault_of(&dot, setup_caller(), WRITE, args).await,
                Code::BadName,
                "{json}"
            );
        }
        // Anything else that does not read is Kuri Link's bad arguments.
        let e = dot
            .clone()
            .call(setup_caller(), WRITE.into(), Value::Map(vec![]))
            .await
            .unwrap_err();
        assert!(matches!(e, AppError::BadArgs(_)), "{e:?}");
    }

    /// It is refused from now on, and a log that has it reads as if it said
    /// nothing.
    #[test]
    fn whether_a_minor_reaches_agents_is_not_said() {
        let set = |person: &str| Change::SetAgents {
            person: person.parse().unwrap(),
            allowed: true,
        };
        let mut log = Sqlite::in_memory();
        for (number, change) in (1..).zip([add("ana", true), add("bo", false), set("bo")]) {
            let at = 42;
            log.append(&Entry { number, at, change }).unwrap();
        }
        let dot = Dot::new(Box::new(log)).unwrap();
        for person in ["ana", "bo"] {
            assert_eq!(write(&dot, 3, set(person)), Err(Code::MinorAgent));
        }
        let State { number, household } = dot.state(&setup_caller()).unwrap();
        assert_eq!((number, household.persons.len()), (3, 2));
        let agent = Change::AddAgent {
            agent: "helper".parse().unwrap(),
            acts_for: "bo".parse().unwrap(),
        };
        assert_eq!(write(&dot, 3, agent), Err(Code::MinorAgent));
        assert_eq!(write(&dot, 3, add("cy", false)), Ok(4));
    }

    #[test]
    fn a_long_log_is_folded_and_read_in_pieces() {
        let dot = dot();
        write(&dot, 0, add("ana", true)).unwrap();
        let count = MAX_READ as u64 + 20;
        for i in 1..count {
            let service = format!("s{i}").parse().unwrap();
            assert_eq!(write(&dot, i, Change::AddService { service }), Ok(i + 1));
        }
        let read = |after, limit| {
            dot.read(&setup_caller(), ReadArgs { after, limit })
                .unwrap()
        };
        assert_eq!(read(0, None).entries.len(), MAX_READ);
        assert_eq!(read(0, Some(u32::MAX)).entries.len(), MAX_READ);
        assert_eq!(read(0, Some(3)).entries.len(), 3);
        let tail = read(MAX_READ as u64, None);
        assert_eq!(tail.newest, count);
        assert_eq!(tail.entries.len(), 20);

        // Folded again from more than one read's worth.
        let Kept { log, .. } = Arc::into_inner(dot.kept).unwrap().into_inner().unwrap();
        let again = Dot::new(log).unwrap();
        let state = again.state(&setup_caller()).unwrap();
        assert_eq!(state.number, count);
        assert_eq!(state.household.services.len(), count as usize - 1);
    }

    #[tokio::test]
    async fn read_and_state_answer_over_cbor() {
        let dot = Arc::new(dot());
        write(&dot, 0, add("ana", true)).unwrap();
        let call =
            |method: &str, args: Value| dot.clone().call(setup_caller(), method.into(), args);
        let no_limit = Value::Map(vec![(
            Value::Text("after".into()),
            Value::Integer(0.into()),
        )]);
        let read: Read = from_value(call(READ, no_limit).await.unwrap()).unwrap();
        assert_eq!(read.newest, 1);
        assert_eq!(read.entries[0].change, add("ana", true));
        let state: State = from_value(call(STATE, Value::Map(vec![])).await.unwrap()).unwrap();
        assert_eq!(state.number, 1);
        assert!(state.household.persons[&"ana".parse().unwrap()].owner);
    }

    #[tokio::test]
    async fn the_service_answers_over_cbor() {
        let dot = Arc::new(dot());
        let args = to_value(&WriteArgs {
            after: 0,
            change: add("ana", true),
        })
        .unwrap();
        let out = dot
            .clone()
            .call(setup_caller(), WRITE.into(), args)
            .await
            .unwrap();
        assert_eq!(from_value::<Written>(out).unwrap(), Written { number: 1 });

        let refused = dot
            .clone()
            .call(
                claims(&[("person", "ana")]),
                STATE.into(),
                Value::Map(vec![]),
            )
            .await
            .unwrap_err();
        let AppError::Failed(message) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!(Fault::parse(&message).unwrap().code, Code::NotSetup);

        let none = dot
            .call(setup_caller(), "household.drop".into(), Value::Null)
            .await
            .unwrap_err();
        assert!(matches!(none, AppError::NoSuchMethod(_)));
    }
}
