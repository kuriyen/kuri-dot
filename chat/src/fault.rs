//! What chat refuses with: a code to match on, a detail for people.

use std::fmt;

/// Why chat refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Code {
    /// The asker may not use chat at all. Said by the host, which alone
    /// knows who asks.
    NotMember,
    /// An id breaks its rule.
    BadId,
    /// A message's blocks, or a group's name or description, break a rule.
    BadContent,
    /// No such conversation or message, or none the asker may see: the two
    /// are never told apart, so nobody learns of a conversation by asking.
    NotFound,
    /// The message is someone else's.
    NotYours,
    /// Only the group's keeper takes others out of it.
    NotKeeper,
    /// The message was recalled.
    Recalled,
    /// The message was edited as often as one may be.
    TooManyEdits,
    /// The message has as many different reactions as one may have.
    TooManyReactions,
    /// Too many members for one conversation.
    TooManyMembers,
    /// A direct conversation is between its two dots, and stays so.
    Direct,
    /// The id was used already, for something else.
    Conflict,
    /// Two dots that may not be in one conversation, by the host's rules, or
    /// one that does not exist: the two are not told apart.
    Unreachable,
    /// What was asked does not go together, or a cursor is not chat's.
    BadRequest,
    /// A cursor is from later than anything the logs hold: they were put
    /// back from a copy. What the asker has may never have been; it reads
    /// everything again.
    ResumeExpired,
    /// The asker follows from too many places at once, and this one was
    /// closed for a newer; or sends and fetches too many files at once, and
    /// this one waits until another is done. Said by the host, which alone
    /// keeps count.
    TooManyStreams,
    /// The bytes of a file are not here: it was never sent to this
    /// conversation, or so long before the message that it was removed.
    /// Sent again, it is there.
    NoFile,
    /// The file is larger than one may be.
    TooLarge,
    /// There is too little room left where files are kept to take one more.
    /// Said by the host. Messages without a file are still taken.
    NoRoom,
    /// Chat's own storage failed. Asked again under the same id, a write is
    /// still written once.
    Storage,
}

/// Every code, for tests and documentation.
pub const CODES: [Code; 20] = [
    Code::NotMember,
    Code::BadId,
    Code::BadContent,
    Code::NotFound,
    Code::NotYours,
    Code::NotKeeper,
    Code::Recalled,
    Code::TooManyEdits,
    Code::TooManyReactions,
    Code::TooManyMembers,
    Code::Direct,
    Code::Conflict,
    Code::Unreachable,
    Code::BadRequest,
    Code::ResumeExpired,
    Code::TooManyStreams,
    Code::NoFile,
    Code::TooLarge,
    Code::NoRoom,
    Code::Storage,
];

impl Code {
    /// The code as it appears on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::NotMember => "not_member",
            Code::BadId => "bad_id",
            Code::BadContent => "bad_content",
            Code::NotFound => "not_found",
            Code::NotYours => "not_yours",
            Code::NotKeeper => "not_keeper",
            Code::Recalled => "recalled",
            Code::TooManyEdits => "too_many_edits",
            Code::TooManyReactions => "too_many_reactions",
            Code::TooManyMembers => "too_many_members",
            Code::Direct => "direct",
            Code::Conflict => "conflict",
            Code::Unreachable => "unreachable",
            Code::BadRequest => "bad_request",
            Code::ResumeExpired => "resume_expired",
            Code::TooManyStreams => "too_many_streams",
            Code::NoFile => "no_file",
            Code::TooLarge => "too_large",
            Code::NoRoom => "no_room",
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

/// A refusal, printed as `<code>: <detail>`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct Fault {
    /// What to match on.
    pub code: Code,
    /// For people; never parsed.
    pub detail: String,
}

impl Fault {
    pub fn new(code: Code, detail: impl Into<String>) -> Fault {
        Fault {
            code,
            detail: detail.into(),
        }
    }

    /// Reads a fault back from what it prints; `None` if it is not one.
    pub fn parse(message: &str) -> Option<Fault> {
        let (code, detail) = message.split_once(": ")?;
        Some(Fault::new(Code::parse(code)?, detail))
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
        assert_eq!(Fault::parse("not_a_code: x"), None);
    }
}
