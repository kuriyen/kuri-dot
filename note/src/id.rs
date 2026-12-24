//! A note's name.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use kuri_dot_log::{Dot, Id, digest};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::fault::{Code, Fault};

/// A note. Worked out, never picked: see [`NoteId::made`]. It is a name and
/// not a secret.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteId(Arc<str>);

impl NoteId {
    /// The note `by` made in the request it named `request`. The same
    /// request sent again is the same note, and no one else's request can
    /// come to the same id.
    pub fn made(by: &Dot, request: &Id) -> NoteId {
        NoteId(digest(&[by.as_str(), request.as_str()]).into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for NoteId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<NoteId, Fault> {
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if s.len() != 32 || !s.bytes().all(hex) {
            let detail = format!("{s:?} is not a note's id");
            return Err(Fault::new(Code::BadId, detail));
        }
        Ok(NoteId(s.into()))
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for NoteId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for NoteId {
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
    fn a_note_is_named_by_who_made_it_and_in_which_request() {
        let made =
            |by: &str, request: &str| NoteId::made(&by.parse().unwrap(), &request.parse().unwrap());
        let one = made("ana", "r1");
        assert_eq!(one, made("ana", "r1"));
        assert_ne!(one, made("ana", "r2"));
        assert_ne!(one, made("bo", "r1"));
        assert_eq!(one.as_str().parse::<NoteId>().unwrap(), one);
        // Written down: another server, or a later version, must come to
        // the very same id.
        assert_eq!(one.as_str(), "1f9acd8d3bce21363a54433421697f84");
        for bad in ["", "ana", &"A".repeat(32), &"a".repeat(31)] {
            assert_eq!(bad.parse::<NoteId>().unwrap_err().code, Code::BadId);
        }
    }
}
