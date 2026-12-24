//! Who of the home may use an app of kuri-dot's, and whom they may reach:
//! the same for chat, for calendars and for notes.
//!
//! **Who.** A person, from the app or its page, by the claims the gateway
//! puts on their device's request: `person`, a `role` of `app` or `page`,
//! and `household`. Or an agent, by those it puts on an agent's: `agent`,
//! `for` and the role `agent`. An agent asks as itself and never as the
//! person whose it is. A claim that is missing or says anything else is
//! refused. The claims say who asks; that they are still of the household,
//! and an agent still that person's, is asked of the household itself,
//! which may have changed since the gateway last heard. No name in a
//! request's arguments is ever read as the caller.
//!
//! **Who has the app.** Once the household says which services the home
//! runs, an app is for those who were given it, as it says, and their agents.
//! Whoever was not is not here, as if they were not in the household: they
//! are named to nobody, and nobody reaches them. Before it says so of any
//! service, as in a home set up by hand, everyone has it.
//!
//! **Whom.** Everyone in the household may reach everyone in it, its agents
//! included, but for minors: they reach no agent, and no agent reaches them.

use ciborium::value::Error::Custom;
use kuri_dot_log::directory::Apart;
use kuri_dot_log::store::Answer;
use kuri_dot_log::{BadId, Directory, Dot, StoreError};
use kuri_link::{AppError, Caller, Role, Value};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::household::{Display, Household, Name};
use crate::service::Residents;

/// The home, as one app of it sees it.
#[derive(Debug, Clone)]
pub struct Home {
    residents: Residents,
    app: Name,
}

/// Whom one who asks may reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct People {
    /// The asker, a person or an agent.
    pub me: OnePerson,
    /// The other people the asker may reach, by name.
    pub people: Vec<OnePerson>,
    /// The other agents they may reach, by name.
    pub agents: Vec<OneAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnePerson {
    pub dot: Dot,
    /// What they are called; none if nothing but their name.
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneAgent {
    pub dot: Dot,
    pub display: Option<String>,
    /// Whose it is.
    #[serde(rename = "for")]
    pub acts_for: Dot,
}

/// Why the home does not say.
#[derive(Debug)]
pub enum Refused {
    /// The asker may not use the app.
    NotMember(String),
    BadId(BadId),
    Storage(StoreError),
}

impl From<BadId> for Refused {
    fn from(bad: BadId) -> Refused {
        Refused::BadId(bad)
    }
}

impl From<StoreError> for Refused {
    fn from(e: StoreError) -> Refused {
        Refused::Storage(e)
    }
}

/// What a dot is in the household.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Person { minor: bool },
    Agent,
}

impl Home {
    /// The home of `residents`, for the service named `app`.
    pub fn new(residents: Residents, app: &str) -> Home {
        let app = app.parse().expect("a service's name");
        Home { residents, app }
    }

    /// The person or agent asking, if they are one who may.
    pub async fn who(&self, caller: &Caller) -> Result<Dot, Refused> {
        let refused = || {
            Refused::NotMember(format!(
                "{} is for the home's people, from the app or its page, and its agents",
                self.app.as_str()
            ))
        };
        let (name, acts_for) = match caller.agent() {
            Some(agent) => (agent.name, Some(agent.acts_for)),
            None => {
                let device = matches!(caller.role(), Some(Role::App | Role::Page));
                let person = caller.person().filter(|_| device);
                let person = person.filter(|_| in_household(&caller.claims));
                (person.ok_or_else(refused)?, None)
            }
        };
        let dot: Dot = name.as_str().parse()?;
        // Neither passes for the other, whatever name the claims hold.
        let asker = dot.clone();
        let of_it = move |h: &Household, app: &Name| match (kind(h, app, &asker), &acts_for) {
            (Some(Kind::Person { .. }), None) => true,
            (Some(Kind::Agent), Some(person)) => h.agents.iter().any(|(name, agent)| {
                name.as_str() == asker.as_str() && agent.acts_for.as_str() == person.as_str()
            }),
            _ => false,
        };
        match self.look(of_it).await? {
            true => Ok(dot),
            false => Err(refused()),
        }
    }

    /// Whom `me` may reach: those [`Directory::apart`] would let them be with.
    pub async fn people(&self, me: &Dot) -> Result<People, Refused> {
        let me = me.clone();
        self.look(move |h, app| people(h, app, &me)).await?
    }

    /// Those of `there` who are to leave when `person` may no longer use the
    /// app: they and their agents, and whoever else the household has no
    /// longer. None if they may.
    ///
    /// Someone removed took their agents with them, and the household no
    /// longer says whose those were: whoever it has no longer goes. Not
    /// whoever has not the app, who may be about to be given it.
    pub(crate) async fn leaving(
        &self,
        person: Name,
        there: Vec<Dot>,
    ) -> Result<Vec<Dot>, StoreError> {
        self.look(move |h, app| {
            if h.persons.contains_key(&person) && has(h, app, &person) {
                return Vec::new();
            }
            let leaves = |dot: &Dot| match dot.as_str().parse::<Name>() {
                Ok(name) if name == person => true,
                Ok(name) => match h.agents.get(&name) {
                    Some(agent) => agent.acts_for == person,
                    None => !h.persons.contains_key(&name),
                },
                Err(_) => true,
            };
            there.into_iter().filter(leaves).collect()
        })
        .await
    }

    /// Asks the household off the async threads: it is locked while a change
    /// to it is written to disk.
    fn look<'a, T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Household, &Name) -> T + Send + 'static,
    ) -> Answer<'a, T> {
        let Home { residents, app } = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || residents.look(|h| ask(h, &app)))
                .await
                .map_err(|e| StoreError(format!("the household: the call stopped: {e}")))
        })
    }
}

impl Directory for Home {
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a> {
        let (there, new) = (there.to_vec(), new.to_vec());
        self.look(move |h, app| apart(h, app, &there, &new))
    }

    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        let mut dots = dots.to_vec();
        self.look(move |h, app| {
            dots.retain(|dot| kind(h, app, dot).is_none());
            dots
        })
    }

    fn reached<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        let (by, mut dots) = (by.clone(), dots.to_vec());
        // All of them in one look.
        self.look(move |h, app| {
            let with = std::slice::from_ref(&by);
            dots.retain(|dot| {
                *dot == by || apart(h, app, with, std::slice::from_ref(dot)).is_none()
            });
            dots
        })
    }

    /// Whoever the household has no longer may have been a minor or an
    /// agent: they are kept from the one and from the other.
    fn kept<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        let (by, mut dots) = (by.clone(), dots.to_vec());
        self.look(move |h, _| {
            let mine = resident(h, &by).map(|(kind, _)| kind);
            dots.retain(|dot| {
                let theirs = resident(h, dot).map(|(kind, _)| kind);
                *dot != by
                    && match (mine, theirs) {
                        (Some(mine), Some(theirs)) => kept_apart(mine, theirs),
                        (Some(Kind::Person { minor: false }), None) => false,
                        _ => true,
                    }
            });
            dots
        })
    }
}

/// What `dot` is now, and whose services it uses; none if the household has
/// them no longer or never had.
fn resident(household: &Household, dot: &Dot) -> Option<(Kind, Name)> {
    let name: Name = dot.as_str().parse().ok()?;
    if let Some(member) = household.persons.get(&name) {
        let minor = member.minor;
        return Some((Kind::Person { minor }, name));
    }
    let agent = household.agents.get(&name)?;
    Some((Kind::Agent, agent.acts_for.clone()))
}

/// The same, and none if they have not the app.
fn kind(household: &Household, app: &Name, dot: &Dot) -> Option<Kind> {
    let (kind, person) = resident(household, dot)?;
    has(household, app, &person).then_some(kind)
}

/// Whether `person` may use `app`. Everyone may where the household has not
/// been told of any service.
fn has(household: &Household, app: &Name, person: &Name) -> bool {
    household.services.is_empty() || household.uses(person, app)
}

/// Whether two that are both here are kept from one another.
fn kept_apart(a: Kind, b: Kind) -> bool {
    matches!(
        (a, b),
        (Kind::Agent, Kind::Person { minor: true }) | (Kind::Person { minor: true }, Kind::Agent)
    )
}

/// See [`Directory::apart`].
fn apart(household: &Household, app: &Name, there: &[Dot], new: &[Dot]) -> Option<(Dot, Dot)> {
    let mut before: Vec<(&Dot, Option<Kind>)> = there
        .iter()
        .map(|dot| (dot, kind(household, app, dot)))
        .collect();
    for dot in new {
        let Some(this) = kind(household, app, dot) else {
            let other = there.first().unwrap_or(dot);
            return Some((dot.clone(), other.clone()));
        };
        let kept = |(_, other): &&(&Dot, Option<Kind>)| other.is_some_and(|o| kept_apart(this, o));
        if let Some((other, _)) = before.iter().find(kept) {
            return Some((dot.clone(), (*other).clone()));
        }
        before.push((dot, Some(this)));
    }
    None
}

fn people(household: &Household, app: &Name, me: &Dot) -> Result<People, Refused> {
    let one = |name: &Name, display: &Option<Display>| {
        Ok::<_, Refused>(OnePerson {
            dot: name.as_str().parse()?,
            display: display.as_ref().map(|d| d.as_str().to_owned()),
        })
    };
    // They were when they were let in, and may have been removed since.
    let gone = || Refused::NotMember("no longer of the household".into());
    let mine = kind(household, app, me).ok_or_else(gone)?;
    let (mut asker, mut people, mut agents) = (None, Vec::new(), Vec::new());
    for (name, member) in &household.persons {
        let person = one(name, &member.display)?;
        let theirs = Kind::Person {
            minor: member.minor,
        };
        if person.dot == *me {
            asker = Some(person);
        } else if has(household, app, name) && !kept_apart(mine, theirs) {
            people.push(person);
        }
    }
    for (name, agent) in &household.agents {
        let OnePerson { dot, display } = one(name, &agent.display)?;
        if dot == *me {
            asker = Some(OnePerson { dot, display });
        } else if has(household, app, &agent.acts_for) && !kept_apart(mine, Kind::Agent) {
            agents.push(OneAgent {
                dot,
                display,
                acts_for: agent.acts_for.as_str().parse()?,
            });
        }
    }
    Ok(People {
        me: asker.ok_or_else(gone)?,
        people,
        agents,
    })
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

/// A request's arguments, read. What breaks a rule with a fault of its own,
/// which `is_fault` knows by what it prints, is refused with that; anything
/// else that does not read is Kuri Link's bad arguments.
pub(crate) fn decode<T: DeserializeOwned>(
    args: Value,
    is_fault: impl Fn(&str) -> bool,
) -> Result<T, AppError> {
    args.deserialized().map_err(|Custom(message)| {
        if is_fault(&message) {
            AppError::Failed(message)
        } else {
            AppError::BadArgs(message)
        }
    })
}

/// Unix milliseconds.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
