//! Faults: what kuri-dot refuses with, and how a client tells them apart.
//!
//! Kuri Link gives an application one fault, carrying a text message.
//! kuri-dot's message is always `<code>: <detail>`: `code` is one of
//! [`Code`], snake_case and stable; `detail` is for people. A client matches
//! on the code, never on the prose.

use std::fmt;

use kuri_link::AppError;

/// Why kuri-dot refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// The caller may not use this method. The household is read and
    /// written by setup alone.
    NotSetup,
    /// A person's, service's or device's name, or a ticket's, breaks its
    /// rule.
    BadName,
    /// No such person, device, service or ticket in the household now.
    NotFound,
    /// The name was given to a person or an agent once already, or a helper
    /// has it. A name is never given twice, so a new person can never inherit
    /// what an old one left.
    NameUsed,
    /// The device, service, ticket or grant is there already.
    Conflict,
    /// The change would change nothing: the person is already a minor, an
    /// owner, or not one.
    NoChange,
    /// The change would leave the household with no owner.
    LastOwner,
    /// An owner is an adult: a minor cannot be made one, nor one made a
    /// minor.
    MinorOwner,
    /// An agent is an adult's: a minor cannot be given one, nor whoever has
    /// one be made a minor. Nor has a minor a helper before they may reach
    /// agents.
    MinorAgent,
    /// A write named a number that is no longer the newest; the detail
    /// names the newest.
    Moved,
    /// kuri-dot's own storage failed.
    Storage,
}

/// Every code, for tests and documentation.
pub const CODES: [Code; 11] = [
    Code::NotSetup,
    Code::BadName,
    Code::NotFound,
    Code::NameUsed,
    Code::Conflict,
    Code::NoChange,
    Code::LastOwner,
    Code::MinorOwner,
    Code::MinorAgent,
    Code::Moved,
    Code::Storage,
];

impl Code {
    /// The code as it appears on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::NotSetup => "not_setup",
            Code::BadName => "bad_name",
            Code::NotFound => "not_found",
            Code::NameUsed => "name_used",
            Code::Conflict => "conflict",
            Code::NoChange => "no_change",
            Code::LastOwner => "last_owner",
            Code::MinorOwner => "minor_owner",
            Code::MinorAgent => "minor_agent",
            Code::Moved => "moved",
            Code::Storage => "storage",
        }
    }

    /// The code named by `s`, if it is one.
    pub fn parse(s: &str) -> Option<Code> {
        CODES.into_iter().find(|code| code.as_str() == s)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A refusal: a code to match on and a detail for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct Fault {
    /// What to match on.
    pub code: Code,
    /// For people; never parsed.
    pub detail: String,
}

impl Fault {
    /// A fault with `code` and `detail`.
    pub fn new(code: Code, detail: impl Into<String>) -> Fault {
        Fault {
            code,
            detail: detail.into(),
        }
    }

    /// Reads a fault from the message of a Kuri Link application fault;
    /// `None` if it did not come from kuri-dot.
    pub fn parse(message: &str) -> Option<Fault> {
        let (code, detail) = message.split_once(": ")?;
        Some(Fault::new(Code::parse(code)?, detail))
    }
}

impl From<Fault> for AppError {
    fn from(fault: Fault) -> AppError {
        AppError::Failed(fault.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_reads_back() {
        for code in CODES {
            let fault = Fault::new(code, "a detail: with a colon");
            assert_eq!(Fault::parse(&fault.to_string()), Some(fault));
        }
        assert_eq!(Fault::parse("no code here"), None);
        assert_eq!(Fault::parse("not_a_code: x"), None);
    }
}
