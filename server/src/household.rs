//! The household: who lives in the home, who among them is under age and
//! who is an owner, their agents, their devices, and the services each may
//! use.
//!
//! It is kept as a numbered log of [`Change`]s. [`Household`] is the log
//! folded up to some number: [`Household::apply`] checks one change against
//! it and, only if the change is allowed, makes it. A refused change leaves
//! the household as it was.
//!
//! Every rule a change is checked against is here, so the same household is
//! the same whoever folds it:
//! - A name once given to a person or an agent is never given again to
//!   either, nor to a helper.
//! - A person is a minor until said otherwise, and every change says it: a
//!   person added names `minor` and `owner` both, with no default.
//! - An owner is an adult.
//! - Once the household has anyone, it has an owner: the first person added
//!   is one, and the last owner can neither be removed nor stop being one.
//!   Otherwise no one could reach setup again.
//! - A device is paired from a ticket written here first, for one person and
//!   one role, and the ticket pairs only that one device.
//! - An agent is one person's, an adult's, and is no person: nothing is
//!   given to it. A minor may not reach agents until an owner says so.
//! - A program that acts for someone is paired as an agent: as one of theirs
//!   above, or as a helper, which is no one here. A helper's name says which
//!   of its person's it is and no more, so each person may have one of the
//!   same name. Neither becomes the other without being paired again. A minor
//!   has helpers only while they may reach agents.
//! - A person has at most one account outside the home, and an account is at
//!   most one person's.
//! - Removing a person takes their agents, their devices, their tickets and
//!   what they were given with them, and removing an agent takes its own;
//!   removing a service takes it from everyone.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use kuri_link::{PeerId, Person};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::fault::{Code, Fault};

/// A person's name, or a service's: `1` to 64 bytes of `a-z`, `0-9` and
/// `-`, as Kuri Link names a person.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(String);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Name {
    type Err = Fault;

    fn from_str(s: &str) -> Result<Name, Fault> {
        Person::new(s)
            .map(|p| Name(p.as_str().to_owned()))
            .map_err(|_| {
                Fault::new(
                    Code::BadName,
                    format!("{s:?} is not a name: 1 to 64 bytes of a-z, 0-9 and -"),
                )
            })
    }
}

/// A paired device, by its key, in the form Kuri Link prints it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Device(String);

impl Device {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<PeerId> for Device {
    fn from(id: PeerId) -> Device {
        Device(id.to_string())
    }
}

impl FromStr for Device {
    type Err = Fault;

    /// Read as Kuri Link reads a key, and kept as it prints one, so one
    /// device is never two entries.
    fn from_str(s: &str) -> Result<Device, Fault> {
        s.parse::<PeerId>()
            .map(Device::from)
            .map_err(|e| Fault::new(Code::BadName, format!("{s:?} is not a device's key: {e}")))
    }
}

/// A pairing ticket, by the name the gateway gave it: `1` to 128 bytes of
/// ASCII letters, digits, `-` and `_`. Never the ticket itself, which pairs
/// a device and is not kept here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TicketId(String);

impl TicketId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for TicketId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<TicketId, Fault> {
        let fits = !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if fits {
            Ok(TicketId(s.to_owned()))
        } else {
            Err(Fault::new(
                Code::BadName,
                format!("{s:?} is not a ticket's name: 1 to 128 bytes of A-Z, a-z, 0-9, - and _"),
            ))
        }
    }
}

/// What people call a person or an agent: 1 to 64 characters on one line,
/// in any script. Two may be called the same: it says nothing of who is who.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Display(String);

impl Display {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Display {
    type Err = Fault;

    fn from_str(s: &str) -> Result<Display, Fault> {
        // These turn the text after them around, and could make one name
        // look like another, or what stands beside it.
        let turns = |c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        let fits = !s.is_empty()
            && s.trim() == s
            && s.chars().count() <= 64
            && !s.chars().any(|c| c.is_control() || turns(c));
        if fits {
            Ok(Display(s.to_owned()))
        } else {
            Err(Fault::new(
                Code::BadName,
                format!("{s:?} is not what to call someone: 1 to 64 characters on one line"),
            ))
        }
    }
}

/// An account outside the home, by the id its own service never gives to
/// another: 1 to 128 bytes, no spaces. Kept and compared, never read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Account(String);

impl Account {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Account {
    type Err = Fault;

    fn from_str(s: &str) -> Result<Account, Fault> {
        let odd = |c: char| c.is_control() || c.is_whitespace();
        if s.is_empty() || s.len() > 128 || s.chars().any(odd) {
            return Err(Fault::new(
                Code::BadName,
                format!("{s:?} is not an account's id: 1 to 128 bytes, no spaces"),
            ));
        }
        Ok(Account(s.to_owned()))
    }
}

macro_rules! text_serde {
    ($($t:ty),*) => {$(
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                // The whole fault, code first, so a request that names a bad
                // name is refused with `bad_name` (`service::decode`).
                s.parse().map_err(|e: Fault| serde::de::Error::custom(e))
            }
        }
    )*};
}

text_serde!(Name, Device, TicketId, Display, Account);

/// What a device is paired as. It never changes: a device paired as one
/// role is removed and another paired to use it as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The native app on a person's phone or computer.
    App,
    /// The setup page, for its person.
    Setup,
    /// The app's web page, for its person.
    Page,
    /// The preview page.
    Preview,
    /// A program that acts for its person, under a name of its own.
    Agent,
}

/// One change to the household, as setup writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// A person is added. The first person added is an owner.
    AddPerson {
        person: Name,
        minor: bool,
        owner: bool,
    },
    /// A person is removed, with their agents, their devices, their tickets
    /// not yet used and the services they were given. The names stay used.
    RemovePerson { person: Name },
    /// A person is said to be under age, or not. Their helpers are unpaired
    /// when they are.
    SetMinor { person: Name, minor: bool },
    /// A person is made an owner, or stops being one.
    SetOwner { person: Name, owner: bool },
    /// What a person or an agent is called, or no longer anything but their
    /// name.
    SetDisplay {
        name: Name,
        #[serde(deserialize_with = "said")]
        display: Option<Display>,
    },
    /// A person is the one who has this account outside the home, or none.
    SetAccount {
        person: Name,
        #[serde(deserialize_with = "said")]
        account: Option<Account>,
    },
    /// An agent of a person's is added.
    AddAgent {
        agent: Name,
        /// The person, by the word their agent's claims use.
        #[serde(rename = "for")]
        acts_for: Name,
    },
    /// An agent is removed, with what is paired as it and its tickets not
    /// yet used. Its name stays used.
    RemoveAgent { agent: Name },
    /// A minor may reach agents, or may not, as before anyone said so: their
    /// helpers are unpaired then.
    SetAgents { person: Name, allowed: bool },
    /// The gateway issued a ticket that pairs one device for this person and
    /// role, good until `expires` (Unix seconds). Whether it is redeemed in
    /// time is the gateway's to judge; this records whose it is.
    IssueTicket {
        ticket: TicketId,
        person: Name,
        role: Role,
        /// For [`Role::Agent`], and for no other: the agent of the person's
        /// it pairs, or the helper.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<Name>,
        expires: u64,
    },
    /// A ticket not yet redeemed is withdrawn.
    WithdrawTicket { ticket: TicketId },
    /// A device redeemed a ticket: it is paired for the ticket's person and
    /// role, and the ticket is used.
    PairDevice { device: Device, ticket: TicketId },
    /// A device is unpaired.
    RemoveDevice { device: Device },
    /// The home runs a service.
    AddService { service: Name },
    /// The home stops running a service; no one keeps it.
    RemoveService { service: Name },
    /// A person is given a service by name.
    Grant { person: Name, service: Name },
    /// A service given by name is taken back.
    Revoke { person: Name, service: Name },
}

/// Reads a value that may be null and may not be left out: a change that
/// forgot it would clear what is there.
fn said<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

/// A person in the household.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub minor: bool,
    pub owner: bool,
    /// The services given to this person by name. An owner may use every
    /// service the home runs; these are the ones they keep if they stop
    /// being one.
    pub services: BTreeSet<Name>,
    pub display: Option<Display>,
    pub account: Option<Account>,
    /// Whether they may reach agents: an adult may, a minor once an owner
    /// has said so.
    pub reaches_agents: bool,
}

/// An agent in the household.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    /// The person whose it is.
    #[serde(rename = "for")]
    pub acts_for: Name,
    pub display: Option<Display>,
}

/// A paired device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paired {
    /// Whose it is; of an agent or a helper, whom it acts for.
    pub person: Name,
    pub role: Role,
    /// The agent or the helper it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Name>,
}

/// A ticket issued and not yet redeemed or withdrawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub person: Name,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Name>,
    pub expires: u64,
}

/// The household, as its log says up to some number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Household {
    pub persons: BTreeMap<Name, Member>,
    pub agents: BTreeMap<Name, Agent>,
    /// Every name ever given to a person or an agent, the names of those
    /// removed included.
    pub used: BTreeSet<Name>,
    pub devices: BTreeMap<Device, Paired>,
    pub tickets: BTreeMap<TicketId, Ticket>,
    pub services: BTreeSet<Name>,
}

impl Household {
    /// Makes `change` if the household allows it; otherwise says why not and
    /// leaves the household as it was.
    pub fn apply(&mut self, change: &Change) -> Result<(), Fault> {
        match change {
            Change::AddPerson {
                person,
                minor,
                owner,
            } => {
                self.unused(person)?;
                if *minor && *owner {
                    return Err(minor_owner(person));
                }
                if self.persons.is_empty() && !owner {
                    return Err(Fault::new(
                        Code::LastOwner,
                        "the first person in the household is an owner",
                    ));
                }
                self.used.insert(person.clone());
                self.persons.insert(
                    person.clone(),
                    Member {
                        minor: *minor,
                        owner: *owner,
                        services: BTreeSet::new(),
                        display: None,
                        account: None,
                        reaches_agents: !minor,
                    },
                );
            }
            Change::RemovePerson { person } => {
                let member = self.person(person)?;
                if member.owner {
                    self.another_owner(person)?;
                }
                self.persons.remove(person);
                self.agents.retain(|_, a| &a.acts_for != person);
                self.devices.retain(|_, d| &d.person != person);
                self.tickets.retain(|_, t| &t.person != person);
            }
            Change::SetMinor { person, minor } => {
                let member = self.person(person)?;
                if member.minor == *minor {
                    return Err(no_change(
                        person,
                        if *minor { "a minor" } else { "an adult" },
                    ));
                }
                if *minor && member.owner {
                    return Err(minor_owner(person));
                }
                if *minor && self.agents.values().any(|a| &a.acts_for == person) {
                    return Err(minor_agent(person));
                }
                let member = self.member(person);
                member.minor = *minor;
                member.reaches_agents = !minor;
                if *minor {
                    self.unpair_agents(|whose, _| whose == person);
                }
            }
            Change::SetOwner { person, owner } => {
                let member = self.person(person)?;
                if member.owner == *owner {
                    return Err(no_change(
                        person,
                        if *owner { "an owner" } else { "not an owner" },
                    ));
                }
                if *owner && member.minor {
                    return Err(minor_owner(person));
                }
                if !owner {
                    self.another_owner(person)?;
                }
                self.member(person).owner = *owner;
            }
            Change::SetDisplay { name, display } => {
                let called = match (self.persons.get_mut(name), self.agents.get_mut(name)) {
                    (Some(person), _) => &mut person.display,
                    (None, Some(agent)) => &mut agent.display,
                    (None, None) => return Err(nobody(name)),
                };
                if called == display {
                    return Err(no_change(name, "called that"));
                }
                called.clone_from(display);
            }
            Change::SetAccount { person, account } => {
                if self.person(person)?.account == *account {
                    return Err(no_change(person, "said to have that account"));
                }
                if account.is_some() && self.persons.values().any(|m| m.account == *account) {
                    return Err(Fault::new(
                        Code::Conflict,
                        "the account is another person's already",
                    ));
                }
                self.member(person).account.clone_from(account);
            }
            Change::AddAgent { agent, acts_for } => {
                self.unused(agent)?;
                if self.person(acts_for)?.minor {
                    return Err(minor_agent(acts_for));
                }
                self.used.insert(agent.clone());
                self.agents.insert(
                    agent.clone(),
                    Agent {
                        acts_for: acts_for.clone(),
                        display: None,
                    },
                );
            }
            Change::RemoveAgent { agent } => {
                if self.agents.remove(agent).is_none() {
                    return Err(Fault::new(Code::NotFound, format!("no agent {agent}")));
                }
                // No helper has the name of an agent there is.
                self.unpair_agents(|_, name| name == agent);
            }
            Change::SetAgents { person, allowed } => {
                let member = self.person(person)?;
                if !member.minor {
                    return Err(no_change(person, "an adult, who may reach agents"));
                }
                if member.reaches_agents == *allowed {
                    return Err(no_change(
                        person,
                        if *allowed { "allowed" } else { "not allowed" },
                    ));
                }
                self.member(person).reaches_agents = *allowed;
                if !allowed {
                    self.unpair_agents(|whose, _| whose == person);
                }
            }
            Change::IssueTicket {
                ticket,
                person,
                role,
                agent,
                expires,
            } => {
                self.person(person)?;
                match (role, agent) {
                    (Role::Agent, Some(agent)) => self.acts_for(agent, person)?,
                    (Role::Agent, None) => {
                        return Err(Fault::new(
                            Code::BadName,
                            "an agent's ticket says which agent it is for",
                        ));
                    }
                    (_, Some(agent)) => {
                        return Err(Fault::new(
                            Code::BadName,
                            format!("the ticket is a device's, and is not for an agent, {agent}"),
                        ));
                    }
                    (_, None) => {}
                }
                if self.tickets.contains_key(ticket) {
                    return Err(Fault::new(
                        Code::Conflict,
                        format!("ticket {ticket} is written already"),
                    ));
                }
                self.tickets.insert(
                    ticket.clone(),
                    Ticket {
                        person: person.clone(),
                        role: *role,
                        agent: agent.clone(),
                        expires: *expires,
                    },
                );
            }
            Change::WithdrawTicket { ticket } => {
                self.ticket(ticket)?;
                self.tickets.remove(ticket);
            }
            Change::PairDevice { device, ticket } => {
                self.ticket(ticket)?;
                if self.devices.contains_key(device) {
                    return Err(Fault::new(
                        Code::Conflict,
                        format!("device {device} is paired already"),
                    ));
                }
                let Ticket {
                    person,
                    role,
                    agent,
                    expires: _,
                } = self.tickets.remove(ticket).expect("checked");
                let paired = Paired {
                    person,
                    role,
                    agent,
                };
                self.devices.insert(device.clone(), paired);
            }
            Change::RemoveDevice { device } => {
                if self.devices.remove(device).is_none() {
                    return Err(Fault::new(
                        Code::NotFound,
                        format!("no device {device} is paired"),
                    ));
                }
            }
            Change::AddService { service } => {
                if !self.services.insert(service.clone()) {
                    return Err(Fault::new(
                        Code::Conflict,
                        format!("the home runs {service} already"),
                    ));
                }
            }
            Change::RemoveService { service } => {
                self.service(service)?;
                self.services.remove(service);
                for member in self.persons.values_mut() {
                    member.services.remove(service);
                }
            }
            Change::Grant { person, service } => {
                self.service(service)?;
                if self.person(person)?.services.contains(service) {
                    return Err(Fault::new(
                        Code::Conflict,
                        format!("{person} was given {service} already"),
                    ));
                }
                self.member(person).services.insert(service.clone());
            }
            Change::Revoke { person, service } => {
                if !self.person(person)?.services.contains(service) {
                    return Err(Fault::new(
                        Code::NotFound,
                        format!("{person} was not given {service}"),
                    ));
                }
                self.member(person).services.remove(service);
            }
        }
        Ok(())
    }

    /// Whether `person` may use `service`: an owner every one the home runs,
    /// anyone else those they were given.
    pub fn uses(&self, person: &Name, service: &Name) -> bool {
        let given = |member: &Member| member.owner || member.services.contains(service);
        self.services.contains(service) && self.persons.get(person).is_some_and(given)
    }

    fn person(&self, person: &Name) -> Result<&Member, Fault> {
        self.persons.get(person).ok_or_else(|| nobody(person))
    }

    fn unused(&self, name: &Name) -> Result<(), Fault> {
        if self.used.contains(name) {
            return Err(Fault::new(
                Code::NameUsed,
                format!("{name} was given to someone already"),
            ));
        }
        // Whoever were given it, the helper would pass for them.
        if let Some((person, _)) = self.paired_agents().find(|(_, agent)| *agent == name) {
            return Err(Fault::new(
                Code::NameUsed,
                format!("{name} is a helper of {person}'s"),
            ));
        }
        Ok(())
    }

    /// Whether something may be paired as `agent`, acting for `person`: an
    /// agent of theirs, or a helper.
    fn acts_for(&self, agent: &Name, person: &Name) -> Result<(), Fault> {
        if !self.person(person)?.reaches_agents {
            return Err(Fault::new(
                Code::MinorAgent,
                format!("{person} is a minor who may not reach agents: none acts for them"),
            ));
        }
        match self.agents.get(agent) {
            Some(theirs) if theirs.acts_for == *person => Ok(()),
            Some(_) => Err(Fault::new(
                Code::NotFound,
                format!("{person} has no agent {agent}"),
            )),
            None if self.used.contains(agent) => Err(Fault::new(
                Code::NameUsed,
                format!("{agent} was given to someone already"),
            )),
            None => Ok(()),
        }
    }

    /// What is paired as an agent or a helper, or has a ticket to be: whom it
    /// acts for, and its name.
    fn paired_agents(&self) -> impl Iterator<Item = (&Name, &Name)> {
        let devices = self.devices.values().map(|d| (&d.person, &d.agent));
        let tickets = self.tickets.values().map(|t| (&t.person, &t.agent));
        let both = devices.chain(tickets);
        both.filter_map(|(person, agent)| Some((person, agent.as_ref()?)))
    }

    /// Unpairs the agents and the helpers `which` holds of, given whom each
    /// acts for and its name, and withdraws their tickets.
    fn unpair_agents(&mut self, which: impl Fn(&Name, &Name) -> bool) {
        let stays = |person: &Name, agent: &Option<Name>| {
            agent.as_ref().is_none_or(|agent| !which(person, agent))
        };
        self.devices.retain(|_, d| stays(&d.person, &d.agent));
        self.tickets.retain(|_, t| stays(&t.person, &t.agent));
    }

    fn member(&mut self, person: &Name) -> &mut Member {
        self.persons.get_mut(person).expect("checked")
    }

    fn ticket(&self, ticket: &TicketId) -> Result<&Ticket, Fault> {
        self.tickets.get(ticket).ok_or_else(|| {
            Fault::new(
                Code::NotFound,
                format!("no ticket {ticket} waits to be redeemed"),
            )
        })
    }

    fn service(&self, service: &Name) -> Result<(), Fault> {
        if self.services.contains(service) {
            Ok(())
        } else {
            Err(Fault::new(
                Code::NotFound,
                format!("the home runs no {service}"),
            ))
        }
    }

    /// Whether an owner other than `person` is left.
    fn another_owner(&self, person: &Name) -> Result<(), Fault> {
        if self.persons.iter().any(|(n, m)| m.owner && n != person) {
            Ok(())
        } else {
            Err(Fault::new(
                Code::LastOwner,
                format!("{person} is the household's last owner"),
            ))
        }
    }
}

fn nobody(name: &Name) -> Fault {
    Fault::new(Code::NotFound, format!("no {name} in the household"))
}

fn minor_agent(person: &Name) -> Fault {
    Fault::new(
        Code::MinorAgent,
        format!("{person} cannot be a minor and have agents: an agent is an adult's"),
    )
}

fn minor_owner(person: &Name) -> Fault {
    Fault::new(
        Code::MinorOwner,
        format!("{person} cannot be a minor and an owner: an owner is an adult"),
    )
}

fn no_change(person: &Name, already: &str) -> Fault {
    Fault::new(Code::NoChange, format!("{person} is {already} already"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Name {
        s.parse().unwrap()
    }

    fn t(s: &str) -> TicketId {
        s.parse().unwrap()
    }

    fn device(seed: u8) -> Device {
        kuri_link::NodeKey::from_bytes(&[seed; 32]).public().into()
    }

    fn add(person: &str, minor: bool, owner: bool) -> Change {
        Change::AddPerson {
            person: n(person),
            minor,
            owner,
        }
    }

    /// ana, an owner; bo, a minor.
    fn home() -> Household {
        let mut h = Household::default();
        h.apply(&add("ana", false, true)).unwrap();
        h.apply(&add("bo", true, false)).unwrap();
        h
    }

    fn refused(h: &mut Household, change: Change) -> Code {
        let before = h.clone();
        let code = h.apply(&change).unwrap_err().code;
        assert_eq!(*h, before, "a refused change changed the household");
        code
    }

    #[test]
    fn the_first_person_is_an_owner() {
        let mut h = Household::default();
        assert_eq!(refused(&mut h, add("bo", false, false)), Code::LastOwner);
        h.apply(&add("ana", false, true)).unwrap();
    }

    #[test]
    fn a_name_is_never_given_twice() {
        let mut h = home();
        assert_eq!(refused(&mut h, add("bo", false, false)), Code::NameUsed);
        h.apply(&Change::RemovePerson { person: n("bo") }).unwrap();
        assert_eq!(refused(&mut h, add("bo", false, false)), Code::NameUsed);
        assert!(h.used.contains(&n("bo")));
    }

    #[test]
    fn an_owner_is_an_adult() {
        let mut h = home();
        assert_eq!(refused(&mut h, add("cy", true, true)), Code::MinorOwner);
        let make_owner = Change::SetOwner {
            person: n("bo"),
            owner: true,
        };
        assert_eq!(refused(&mut h, make_owner), Code::MinorOwner);
        let make_minor = Change::SetMinor {
            person: n("ana"),
            minor: true,
        };
        assert_eq!(refused(&mut h, make_minor), Code::MinorOwner);
    }

    #[test]
    fn the_last_owner_stays() {
        let mut h = home();
        let remove = Change::RemovePerson { person: n("ana") };
        let stop = Change::SetOwner {
            person: n("ana"),
            owner: false,
        };
        assert_eq!(refused(&mut h, remove.clone()), Code::LastOwner);
        assert_eq!(refused(&mut h, stop.clone()), Code::LastOwner);
        h.apply(&add("cy", false, true)).unwrap();
        h.apply(&stop).unwrap();
        h.apply(&remove).unwrap();
        assert_eq!(
            refused(&mut h, Change::RemovePerson { person: n("cy") }),
            Code::LastOwner
        );
    }

    #[test]
    fn a_change_to_what_is_already_so_is_refused() {
        let mut h = home();
        let minor = Change::SetMinor {
            person: n("bo"),
            minor: true,
        };
        assert_eq!(refused(&mut h, minor), Code::NoChange);
        let owner = Change::SetOwner {
            person: n("ana"),
            owner: true,
        };
        assert_eq!(refused(&mut h, owner), Code::NoChange);
    }

    #[test]
    fn a_device_is_paired_from_its_ticket_once() {
        let mut h = home();
        let pair = |d: u8| Change::PairDevice {
            device: device(d),
            ticket: t("T1"),
        };
        assert_eq!(refused(&mut h, pair(1)), Code::NotFound);
        h.apply(&Change::IssueTicket {
            ticket: t("T1"),
            person: n("bo"),
            role: Role::App,
            agent: None,
            expires: 600,
        })
        .unwrap();
        h.apply(&pair(1)).unwrap();
        assert_eq!(
            h.devices[&device(1)],
            Paired {
                person: n("bo"),
                role: Role::App,
                agent: None,
            }
        );
        assert!(h.tickets.is_empty());
        assert_eq!(refused(&mut h, pair(2)), Code::NotFound);
    }

    #[test]
    fn removing_a_person_takes_their_devices_and_tickets() {
        let mut h = home();
        for (ticket, person) in [("T1", "bo"), ("T2", "bo"), ("T3", "ana")] {
            h.apply(&Change::IssueTicket {
                ticket: t(ticket),
                person: n(person),
                role: Role::App,
                agent: None,
                expires: 600,
            })
            .unwrap();
        }
        h.apply(&Change::PairDevice {
            device: device(1),
            ticket: t("T1"),
        })
        .unwrap();
        h.apply(&Change::RemovePerson { person: n("bo") }).unwrap();
        assert!(h.devices.is_empty());
        assert_eq!(h.tickets.keys().collect::<Vec<_>>(), [&t("T3")]);
        let ticket_for_bo = Change::IssueTicket {
            ticket: t("T4"),
            person: n("bo"),
            role: Role::App,
            agent: None,
            expires: 600,
        };
        assert_eq!(refused(&mut h, ticket_for_bo), Code::NotFound);
    }

    #[test]
    fn removing_a_service_takes_it_from_everyone() {
        let mut h = home();
        let library = || n("pub-library");
        let grant = || Change::Grant {
            person: n("bo"),
            service: library(),
        };
        assert_eq!(refused(&mut h, grant()), Code::NotFound);
        h.apply(&Change::AddService { service: library() }).unwrap();
        h.apply(&grant()).unwrap();
        assert_eq!(refused(&mut h, grant()), Code::Conflict);
        h.apply(&Change::RemoveService { service: library() })
            .unwrap();
        assert!(h.persons[&n("bo")].services.is_empty());
        let revoke = Change::Revoke {
            person: n("bo"),
            service: library(),
        };
        assert_eq!(refused(&mut h, revoke), Code::NotFound);
    }

    fn ticket(h: &mut Household, id: &str, person: &str, role: Role) {
        h.apply(&Change::IssueTicket {
            ticket: t(id),
            person: n(person),
            role,
            agent: None,
            expires: 600,
        })
        .unwrap();
    }

    #[test]
    fn a_ticket_is_withdrawn_once() {
        let mut h = home();
        ticket(&mut h, "T1", "bo", Role::Page);
        assert_eq!(
            refused(
                &mut h,
                Change::IssueTicket {
                    ticket: t("T1"),
                    person: n("ana"),
                    role: Role::App,
                    agent: None,
                    expires: 600
                }
            ),
            Code::Conflict
        );
        let withdraw = Change::WithdrawTicket { ticket: t("T1") };
        h.apply(&withdraw).unwrap();
        assert!(h.tickets.is_empty());
        assert_eq!(refused(&mut h, withdraw), Code::NotFound);
    }

    #[test]
    fn a_device_paired_already_keeps_the_ticket_unused() {
        let mut h = home();
        ticket(&mut h, "T1", "bo", Role::App);
        ticket(&mut h, "T2", "ana", Role::Setup);
        h.apply(&Change::PairDevice {
            device: device(1),
            ticket: t("T1"),
        })
        .unwrap();
        let again = Change::PairDevice {
            device: device(1),
            ticket: t("T2"),
        };
        assert_eq!(refused(&mut h, again), Code::Conflict);
        assert!(h.tickets.contains_key(&t("T2")));
        h.apply(&Change::PairDevice {
            device: device(2),
            ticket: t("T2"),
        })
        .unwrap();
        assert_eq!(h.devices[&device(2)].role, Role::Setup);
    }

    #[test]
    fn a_device_is_removed_once() {
        let mut h = home();
        ticket(&mut h, "T1", "bo", Role::App);
        h.apply(&Change::PairDevice {
            device: device(1),
            ticket: t("T1"),
        })
        .unwrap();
        let remove = Change::RemoveDevice { device: device(1) };
        h.apply(&remove).unwrap();
        assert!(h.devices.is_empty());
        assert!(h.persons.contains_key(&n("bo")));
        assert_eq!(refused(&mut h, remove), Code::NotFound);
    }

    #[test]
    fn a_minor_grows_up_and_may_then_be_an_owner() {
        let mut h = home();
        h.apply(&Change::SetMinor {
            person: n("bo"),
            minor: false,
        })
        .unwrap();
        assert!(!h.persons[&n("bo")].minor);
        h.apply(&Change::SetOwner {
            person: n("bo"),
            owner: true,
        })
        .unwrap();
        assert!(h.persons[&n("bo")].owner);
    }

    #[test]
    fn a_service_given_is_taken_back() {
        let mut h = home();
        let drive = || n("pub-drive");
        h.apply(&Change::AddService { service: drive() }).unwrap();
        assert_eq!(
            refused(&mut h, Change::AddService { service: drive() }),
            Code::Conflict
        );
        h.apply(&Change::Grant {
            person: n("bo"),
            service: drive(),
        })
        .unwrap();
        let revoke = Change::Revoke {
            person: n("bo"),
            service: drive(),
        };
        h.apply(&revoke).unwrap();
        assert!(h.persons[&n("bo")].services.is_empty());
        assert!(h.services.contains(&drive()));
        assert_eq!(refused(&mut h, revoke), Code::NotFound);
    }

    fn agent(agent: &str, acts_for: &str) -> Change {
        Change::AddAgent {
            agent: n(agent),
            acts_for: n(acts_for),
        }
    }

    #[test]
    fn an_agent_is_one_adults_and_goes_with_them() {
        let mut h = home();
        h.apply(&add("cy", false, true)).unwrap();
        assert_eq!(refused(&mut h, agent("helper", "bo")), Code::MinorAgent);
        assert_eq!(refused(&mut h, agent("helper", "di")), Code::NotFound);
        assert_eq!(refused(&mut h, agent("bo", "ana")), Code::NameUsed);
        h.apply(&agent("helper", "ana")).unwrap();
        h.apply(&agent("other", "cy")).unwrap();
        assert_eq!(refused(&mut h, add("helper", false, false)), Code::NameUsed);

        // No person: it is given nothing, and no device is paired as it.
        h.apply(&Change::AddService {
            service: n("drive"),
        })
        .unwrap();
        let grant = Change::Grant {
            person: n("helper"),
            service: n("drive"),
        };
        assert_eq!(refused(&mut h, grant), Code::NotFound);
        let pair = Change::IssueTicket {
            ticket: t("T1"),
            person: n("helper"),
            role: Role::App,
            agent: None,
            expires: 600,
        };
        assert_eq!(refused(&mut h, pair), Code::NotFound);
        assert_eq!(refused(&mut h, agent("sub", "helper")), Code::NotFound);

        h.apply(&Change::SetOwner {
            person: n("ana"),
            owner: false,
        })
        .unwrap();
        let minor = Change::SetMinor {
            person: n("ana"),
            minor: true,
        };
        assert_eq!(refused(&mut h, minor), Code::MinorAgent);

        h.apply(&Change::RemovePerson { person: n("ana") }).unwrap();
        assert_eq!(h.agents.keys().collect::<Vec<_>>(), [&n("other")]);
        assert_eq!(refused(&mut h, agent("helper", "cy")), Code::NameUsed);
        let remove = Change::RemoveAgent { agent: n("other") };
        h.apply(&remove).unwrap();
        assert_eq!(refused(&mut h, remove), Code::NotFound);
        assert_eq!(refused(&mut h, agent("other", "cy")), Code::NameUsed);
    }

    #[test]
    fn a_minor_reaches_agents_once_allowed_and_not_after_growing_down() {
        let mut h = home();
        let allow = |person: &str, allowed| Change::SetAgents {
            person: n(person),
            allowed,
        };
        let minor = |minor| Change::SetMinor {
            person: n("bo"),
            minor,
        };
        let may = |h: &Household, person: &str| h.persons[&n(person)].reaches_agents;
        assert!(may(&h, "ana") && !may(&h, "bo"));
        assert_eq!(refused(&mut h, allow("ana", false)), Code::NoChange);
        assert_eq!(refused(&mut h, allow("bo", false)), Code::NoChange);
        h.apply(&allow("bo", true)).unwrap();
        assert!(may(&h, "bo"));
        h.apply(&allow("bo", false)).unwrap();
        h.apply(&minor(false)).unwrap();
        assert!(may(&h, "bo"));
        h.apply(&minor(true)).unwrap();
        assert!(!may(&h, "bo"));
    }

    #[test]
    fn an_account_is_one_persons_at_most() {
        let mut h = home();
        let set = |person: &str, account: Option<&str>| Change::SetAccount {
            person: n(person),
            account: account.map(|a| a.parse().unwrap()),
        };
        h.apply(&set("ana", Some("a-1"))).unwrap();
        assert_eq!(refused(&mut h, set("ana", Some("a-1"))), Code::NoChange);
        assert_eq!(refused(&mut h, set("bo", Some("a-1"))), Code::Conflict);
        assert_eq!(refused(&mut h, set("bo", None)), Code::NoChange);
        h.apply(&set("bo", Some("b-1"))).unwrap();
        h.apply(&set("ana", None)).unwrap();
        h.apply(&set("bo", Some("a-1"))).unwrap();
        // It is free again once its person is gone.
        h.apply(&Change::RemovePerson { person: n("bo") }).unwrap();
        h.apply(&set("ana", Some("a-1"))).unwrap();
        for bad in ["", "a b", "a\n", &"a".repeat(129)] {
            assert!(bad.parse::<Account>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn people_and_agents_are_called_what_they_like() {
        let mut h = home();
        h.apply(&agent("helper", "ana")).unwrap();
        let set = |name: &str, display: Option<&str>| Change::SetDisplay {
            name: n(name),
            display: display.map(|d| d.parse().unwrap()),
        };
        for name in ["ana", "helper"] {
            h.apply(&set(name, Some("安娜"))).unwrap();
            assert_eq!(refused(&mut h, set(name, Some("安娜"))), Code::NoChange);
        }
        h.apply(&set("ana", None)).unwrap();
        assert_eq!(h.persons[&n("ana")].display, None);
        let helper = h.agents[&n("helper")].display.as_ref();
        assert_eq!(helper.unwrap().as_str(), "安娜");
        assert_eq!(refused(&mut h, set("di", None)), Code::NotFound);
        "名".repeat(64).parse::<Display>().unwrap();
        let long = "名".repeat(65);
        for bad in ["", " a", "a ", "a\nb", "a\u{202e}b", &long] {
            assert!(bad.parse::<Display>().is_err(), "{bad:?}");
        }
    }

    fn as_agent(id: &str, person: &str, agent: Option<&str>, role: Role) -> Change {
        Change::IssueTicket {
            ticket: t(id),
            person: n(person),
            role,
            agent: agent.map(n),
            expires: 600,
        }
    }

    /// `agent` paired for `person`, as the device of `seed`.
    fn paired(h: &mut Household, seed: u8, person: &str, agent: &str) {
        let id = format!("T{seed}");
        let issue = as_agent(&id, person, Some(agent), Role::Agent);
        h.apply(&issue).unwrap();
        h.apply(&Change::PairDevice {
            device: device(seed),
            ticket: t(&id),
        })
        .unwrap();
    }

    #[test]
    fn each_person_has_a_helper_of_the_same_name() {
        let mut h = home();
        h.apply(&add("cy", false, false)).unwrap();
        paired(&mut h, 1, "ana", "tinker");
        paired(&mut h, 2, "cy", "tinker");
        let of = |h: &Household, seed| h.devices[&device(seed)].clone();
        assert_eq!(of(&h, 1).person, n("ana"));
        assert_eq!(of(&h, 2).person, n("cy"));
        assert_eq!(of(&h, 2).agent, Some(n("tinker")));
        // A helper is no one here, and its name is not used up.
        assert!(h.agents.is_empty() && !h.used.contains(&n("tinker")));
        // One goes with its person, a ticket for one too; the other stays.
        h.apply(&as_agent("T3", "cy", Some("tinker"), Role::Agent))
            .unwrap();
        h.apply(&Change::RemovePerson { person: n("cy") }).unwrap();
        assert_eq!(h.devices.keys().collect::<Vec<_>>(), [&device(1)]);
        assert!(h.tickets.is_empty());
    }

    #[test]
    fn what_is_paired_as_an_agent_is_that_persons_and_goes_with_it() {
        let mut h = home();
        h.apply(&add("cy", false, false)).unwrap();
        h.apply(&agent("scribe", "ana")).unwrap();
        // Not as someone else's, nor as a person.
        let as_scribe = |person: &str| as_agent("T9", person, Some("scribe"), Role::Agent);
        assert_eq!(refused(&mut h, as_scribe("cy")), Code::NotFound);
        let as_cy = as_agent("T9", "ana", Some("cy"), Role::Agent);
        assert_eq!(refused(&mut h, as_cy), Code::NameUsed);
        paired(&mut h, 1, "ana", "scribe");
        paired(&mut h, 2, "ana", "tinker");
        ticket(&mut h, "T3", "ana", Role::App);
        h.apply(&as_scribe("ana")).unwrap();
        h.apply(&Change::RemoveAgent { agent: n("scribe") })
            .unwrap();
        assert_eq!(h.devices.keys().collect::<Vec<_>>(), [&device(2)]);
        assert_eq!(h.tickets.keys().collect::<Vec<_>>(), [&t("T3")]);
        // Nor does a helper pass for one there was.
        assert_eq!(refused(&mut h, as_scribe("ana")), Code::NameUsed);
    }

    #[test]
    fn a_helper_becomes_no_one_by_its_name() {
        let mut h = home();
        paired(&mut h, 1, "ana", "tinker");
        h.apply(&as_agent("T2", "ana", Some("sweep"), Role::Agent))
            .unwrap();
        for name in ["tinker", "sweep"] {
            assert_eq!(refused(&mut h, add(name, false, false)), Code::NameUsed);
            assert_eq!(refused(&mut h, agent(name, "ana")), Code::NameUsed);
        }
        h.apply(&Change::RemoveDevice { device: device(1) })
            .unwrap();
        h.apply(&agent("tinker", "ana")).unwrap();
    }

    #[test]
    fn a_minor_has_helpers_while_they_may_reach_agents() {
        let mut h = home();
        let ask = as_agent("T1", "bo", Some("tinker"), Role::Agent);
        assert_eq!(refused(&mut h, ask), Code::MinorAgent);
        let allow = |allowed: bool| Change::SetAgents {
            person: n("bo"),
            allowed,
        };
        let minor = |minor: bool| Change::SetMinor {
            person: n("bo"),
            minor,
        };
        for (yes, no) in [(allow(true), allow(false)), (minor(false), minor(true))] {
            h.apply(&yes).unwrap();
            paired(&mut h, 1, "bo", "tinker");
            paired(&mut h, 2, "ana", "tinker");
            ticket(&mut h, "T3", "bo", Role::App);
            h.apply(&as_agent("T4", "bo", Some("tinker"), Role::Agent))
                .unwrap();
            h.apply(&no).unwrap();
            assert_eq!(h.devices.keys().collect::<Vec<_>>(), [&device(2)]);
            assert_eq!(h.tickets.keys().collect::<Vec<_>>(), [&t("T3")]);
            h.apply(&Change::RemoveDevice { device: device(2) })
                .unwrap();
            h.apply(&Change::WithdrawTicket { ticket: t("T3") })
                .unwrap();
        }
    }

    #[test]
    fn a_ticket_names_an_agent_if_it_is_for_one() {
        let mut h = home();
        for (agent, role) in [
            (None, Role::Agent),
            (Some("tinker"), Role::App),
            (Some("tinker"), Role::Page),
        ] {
            let ask = as_agent("T1", "ana", agent, role);
            assert_eq!(refused(&mut h, ask), Code::BadName);
        }
        let json = r#"{"change":"issue_ticket","ticket":"T1","person":"ana","role":"agent","agent":"tinker","expires":600}"#;
        let change: Change = serde_json::from_str(json).unwrap();
        assert_eq!(change, as_agent("T1", "ana", Some("tinker"), Role::Agent));
        assert_eq!(serde_json::to_string(&change).unwrap(), json);
        h.apply(&change).unwrap();
        // One for a device says nothing of agents, as before there were any.
        ticket(&mut h, "T2", "ana", Role::App);
        let tickets = serde_json::to_value(&h.tickets).unwrap();
        assert_eq!(tickets["T1"]["agent"], "tinker");
        assert_eq!(tickets["T2"].get("agent"), None);
    }

    #[test]
    fn whose_an_agent_is_reads_as_in_its_claims() {
        let json = r#"{"change":"add_agent","agent":"helper","for":"ana"}"#;
        let change: Change = serde_json::from_str(json).unwrap();
        assert_eq!(change, agent("helper", "ana"));
        assert_eq!(serde_json::to_string(&change).unwrap(), json);
        let mut h = home();
        h.apply(&change).unwrap();
        let agents = serde_json::to_value(&h.agents).unwrap();
        assert_eq!(agents["helper"]["for"], "ana");
    }

    #[test]
    fn what_is_cleared_is_said_to_be() {
        let read = |json: &str| serde_json::from_str::<Change>(json);
        assert_eq!(
            read(r#"{"change":"set_account","person":"bo","account":null}"#).unwrap(),
            Change::SetAccount {
                person: n("bo"),
                account: None
            }
        );
        assert!(read(r#"{"change":"set_account","person":"bo"}"#).is_err());
        assert!(read(r#"{"change":"set_display","name":"bo"}"#).is_err());
    }

    #[test]
    fn a_change_says_every_claim_and_nothing_else() {
        let read = |json: &str| serde_json::from_str::<Change>(json);
        assert_eq!(
            read(r#"{"change":"add_person","person":"bo","minor":true,"owner":false}"#).unwrap(),
            add("bo", true, false)
        );
        // No default for minor: a person added in a hurry is not an adult.
        assert!(read(r#"{"change":"add_person","person":"bo","owner":false}"#).is_err());
        assert!(
            read(r#"{"change":"add_person","person":"bo","minor":true,"owner":false,"x":1}"#)
                .is_err()
        );
        assert!(
            read(r#"{"change":"add_person","person":"Bo","minor":true,"owner":false}"#).is_err()
        );
        assert!(read(r#"{"change":"pair_device","device":"nope","ticket":"T1"}"#).is_err());
    }
}
