//! Names: a dot's, and what a writer names an entry.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A name that breaks its rule. Printed as `bad_id: <detail>`, the code and
/// the detail of a fault: a host whose request does not read can still tell
/// that a name was why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("bad_id: {0}")]
pub struct BadId(pub String);

/// A dot, by the id its host gave it. Opaque: what is built on a log
/// compares it and never reads anything out of it. 1 to 128 bytes, with no
/// control characters.
///
/// The host must never give one dot's id to another: a log says who
/// wrote what by it, long after the dot is gone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dot(Arc<str>);

/// What a writer named an entry it wrote: 1 to 64 bytes of `A-Z`, `a-z`,
/// `0-9`, `-` and `_`.
///
/// The writer picks it before it sends, at random and long enough never to
/// meet another (a UUID does), and sends the same one when it tries again:
/// that is how a retry is written once. Later entries name this one by it
/// and never by its number, which is only one log's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(Arc<str>);

impl Dot {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Id {
    /// One for an entry the host writes itself: nobody can have used it, or
    /// guess it and use it first.
    pub fn random() -> Id {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).expect("the system gives random bytes");
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Id(hex.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Dot {
    type Err = BadId;

    fn from_str(s: &str) -> Result<Dot, BadId> {
        if s.is_empty() || s.len() > 128 || s.chars().any(char::is_control) {
            return Err(BadId(format!(
                "{s:?} is not a dot: 1 to 128 bytes, no control characters"
            )));
        }
        Ok(Dot(s.into()))
    }
}

impl FromStr for Id {
    type Err = BadId;

    fn from_str(s: &str) -> Result<Id, BadId> {
        let fits = (1..=64).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !fits {
            return Err(BadId(format!(
                "{s:?} is not an id: 1 to 64 bytes of A-Z, a-z, 0-9, - and _"
            )));
        }
        Ok(Id(s.into()))
    }
}

macro_rules! text {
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
                // The code first, so a host can still tell a bad id from
                // arguments that do not read at all.
                String::deserialize(d)?
                    .parse()
                    .map_err(|fault: BadId| serde::de::Error::custom(fault))
            }
        }
    )*};
}

text!(Dot, Id);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_that_break_their_rule_are_refused() {
        for bad in ["", "a b", "é", &"x".repeat(65)] {
            assert!(bad.parse::<Id>().is_err());
        }
        for bad in ["", "a\nb", &"x".repeat(129)] {
            assert!(bad.parse::<Dot>().is_err());
        }
        // A dot is its host's to name, in any script.
        "山田".parse::<Dot>().unwrap();
    }
}
