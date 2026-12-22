//! Names: a dot's, a message's, a conversation's.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::fault::{Code, Fault};

/// A dot, by the id its host gave it. Opaque: chat compares it and never
/// reads anything out of it. 1 to 128 bytes, with no control characters.
///
/// The host must never give one dot's id to another: a conversation says who
/// wrote what by it, long after the dot is gone.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dot(Arc<str>);

/// What a writer named its message, or any other entry it wrote: 1 to 64
/// bytes of `A-Z`, `a-z`, `0-9`, `-` and `_`.
///
/// The writer picks it before it sends, at random and long enough never to
/// meet another (a UUID does), and sends the same one when it tries again:
/// that is how a retry is written once. Replies, edits and recalls name a
/// message by it and never by its number, which is only one log's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MessageId(Arc<str>);

/// A conversation. Worked out, never picked: see [`ConversationId::direct`]
/// and [`ConversationId::group`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversationId(String);

/// A file: the SHA-256 of its bytes, in hex. What it names never changes, so
/// whoever has the bytes can tell that they are all of them and the right
/// ones, and the same bytes sent twice are one file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId(String);

const DIRECT: &str = "direct_";
const GROUP: &str = "group_";

impl ConversationId {
    /// The one direct conversation between `a` and `b`, whichever of them
    /// asks and wherever: two servers that cannot reach each other still
    /// give it the same id.
    ///
    /// Anyone who knows both dots can work it out, so it is a name and not a
    /// secret: only its two dots are ever told that it exists.
    pub fn direct(a: &Dot, b: &Dot) -> ConversationId {
        let (first, second) = if a <= b { (a, b) } else { (b, a) };
        ConversationId(format!("{DIRECT}{}", digest([&first.0, &second.0])))
    }

    /// The group `by` made in the request it named `request`. The same
    /// request sent again is the same group, and no one else's request can
    /// come to the same id.
    pub fn group(by: &Dot, request: &MessageId) -> ConversationId {
        ConversationId(format!("{GROUP}{}", digest([&by.0, &request.0])))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 128 bits of SHA-256 over both parts, in hex. Each part's length goes
/// first, so moving a byte from one part to the other changes the digest.
fn digest(parts: [&str; 2]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hex(&hash.finalize()[..16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_hex(s: &str, length: usize) -> bool {
    let digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    s.len() == length && s.bytes().all(digit)
}

impl Dot {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl MessageId {
    /// One for an entry the host writes itself: nobody can have used it, or
    /// guess it and use it first.
    pub(crate) fn random() -> MessageId {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).expect("the system gives random bytes");
        MessageId(hex(&bytes).into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FileId {
    /// The file whose bytes went through `hash`, all of them.
    pub fn of(hash: Sha256) -> FileId {
        FileId(hex(&hash.finalize()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Dot {
    type Err = Fault;

    fn from_str(s: &str) -> Result<Dot, Fault> {
        if s.is_empty() || s.len() > 128 || s.chars().any(char::is_control) {
            return Err(Fault::new(
                Code::BadId,
                format!("{s:?} is not a dot: 1 to 128 bytes, no control characters"),
            ));
        }
        Ok(Dot(s.into()))
    }
}

impl FromStr for MessageId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<MessageId, Fault> {
        let fits = (1..=64).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !fits {
            return Err(Fault::new(
                Code::BadId,
                format!("{s:?} is not a message's id: 1 to 64 bytes of A-Z, a-z, 0-9, - and _"),
            ));
        }
        Ok(MessageId(s.into()))
    }
}

impl FromStr for ConversationId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<ConversationId, Fault> {
        let hex = s.strip_prefix(DIRECT).or_else(|| s.strip_prefix(GROUP));
        if !hex.is_some_and(|hex| is_hex(hex, 32)) {
            return Err(Fault::new(
                Code::BadId,
                format!("{s:?} is not a conversation's id"),
            ));
        }
        Ok(ConversationId(s.to_owned()))
    }
}

impl FromStr for FileId {
    type Err = Fault;

    fn from_str(s: &str) -> Result<FileId, Fault> {
        if !is_hex(s, 64) {
            return Err(Fault::new(
                Code::BadId,
                format!("{s:?} is not a file's id: a SHA-256, 64 of 0-9 and a-f"),
            ));
        }
        Ok(FileId(s.to_owned()))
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
                // The whole fault, code first, so a host can still tell a
                // bad id from arguments that do not read at all.
                String::deserialize(d)?
                    .parse()
                    .map_err(|fault: Fault| serde::de::Error::custom(fault))
            }
        }
    )*};
}

text!(Dot, MessageId, ConversationId, FileId);

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(s: &str) -> Dot {
        s.parse().unwrap()
    }

    #[test]
    fn a_pair_has_one_conversation_whoever_asks() {
        let (ana, bo) = (dot("ana"), dot("bo"));
        let id = ConversationId::direct(&ana, &bo);
        assert_eq!(id, ConversationId::direct(&bo, &ana));
        assert_ne!(id, ConversationId::direct(&ana, &dot("cy")));
        assert_eq!(id.as_str().parse::<ConversationId>().unwrap(), id);
        // Written down: another server, or a later version, must come to
        // the very same id.
        assert_eq!(id.as_str(), "direct_968528717898afac82bb753db3eacad6");
    }

    #[test]
    fn where_one_name_ends_and_the_next_begins_counts() {
        assert_ne!(
            ConversationId::direct(&dot("a"), &dot("bc")),
            ConversationId::direct(&dot("ab"), &dot("c")),
        );
    }

    #[test]
    fn a_group_is_its_makers_request() {
        let one: MessageId = "r1".parse().unwrap();
        let id = ConversationId::group(&dot("ana"), &one);
        assert_eq!(id, ConversationId::group(&dot("ana"), &one));
        assert_ne!(id, ConversationId::group(&dot("bo"), &one));
        assert_ne!(
            id,
            ConversationId::group(&dot("ana"), &"r2".parse().unwrap())
        );
        assert_eq!(id.as_str().parse::<ConversationId>().unwrap(), id);
    }

    #[test]
    fn ids_that_break_their_rule_are_refused() {
        for bad in ["", "a b", "é", &"x".repeat(65)] {
            assert_eq!(bad.parse::<MessageId>().unwrap_err().code, Code::BadId);
        }
        for bad in ["", "a\nb", &"x".repeat(129)] {
            assert_eq!(bad.parse::<Dot>().unwrap_err().code, Code::BadId);
        }
        for bad in [
            "",
            "direct_",
            "group_XY",
            "other_00000000000000000000000000000000",
        ] {
            assert_eq!(bad.parse::<ConversationId>().unwrap_err().code, Code::BadId);
        }
        // A dot is its host's to name, in any script.
        dot("山田");
    }
}
