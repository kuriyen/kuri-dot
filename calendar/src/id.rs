//! A calendar's name.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use kuri_dot_log::{Dot, Id, digest};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::fault::{Code, Fault};

/// A calendar. Worked out, never picked: see [`CalendarId::own`] and
/// [`CalendarId::made`]. It is a name and not a secret.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarId(Arc<str>);

const OWN: &str = "own_";
const MADE: &str = "made_";

impl CalendarId {
    /// The calendar that is `dot`'s own, there before anything is on it.
    pub fn own(dot: &Dot) -> CalendarId {
        CalendarId(format!("{OWN}{dot}").into())
    }

    /// The calendar `by` made in the request it named `request`. The same
    /// request sent again is the same calendar, and no one else's request
    /// can come to the same id.
    pub fn made(by: &Dot, request: &Id) -> CalendarId {
        let digest = digest(&[by.as_str(), request.as_str()]);
        CalendarId(format!("{MADE}{digest}").into())
    }

    /// Whose own it is, if it is anyone's.
    pub fn owned(&self) -> Option<Dot> {
        self.0.strip_prefix(OWN)?.parse().ok()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for CalendarId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<CalendarId, Fault> {
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        let is_one = match (s.strip_prefix(OWN), s.strip_prefix(MADE)) {
            (Some(dot), _) => dot.parse::<Dot>().is_ok(),
            (_, Some(digest)) => digest.len() == 32 && digest.bytes().all(hex),
            _ => false,
        };
        if !is_one {
            let detail = format!("{s:?} is not a calendar's id");
            return Err(Fault::new(Code::BadId, detail));
        }
        Ok(CalendarId(s.into()))
    }
}

impl fmt::Display for CalendarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for CalendarId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CalendarId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // The whole fault, code first: see `kuri_dot_log::BadId`.
        let parsed = String::deserialize(d)?.parse();
        parsed.map_err(|fault: Fault| serde::de::Error::custom(fault))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calendar_is_named_by_whose_it_is() {
        let ana: Dot = "ana".parse().unwrap();
        let own = CalendarId::own(&ana);
        assert_eq!(own.owned(), Some(ana.clone()));
        assert_eq!(own.as_str().parse::<CalendarId>().unwrap(), own);
        let made = CalendarId::made(&ana, &"r1".parse().unwrap());
        assert_eq!(made.owned(), None);
        assert_eq!(made.as_str().parse::<CalendarId>().unwrap(), made);
        // Written down: another server, or a later version, must come to
        // the very same id.
        assert_eq!(own.as_str(), "own_ana");
        for bad in ["", "own_", "own_a\nb", "made_", "made_XY", "ana"] {
            assert_eq!(bad.parse::<CalendarId>().unwrap_err().code, Code::BadId);
        }
    }
}
