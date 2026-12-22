//! What chat refuses with: a code to match on, a detail for people.

kuri_dot_log::faults! {
    /// The asker may not use chat at all. Said by the host, which alone
    /// knows who asks.
    NotMember = "not_member",
    /// An id breaks its rule.
    BadId = "bad_id",
    /// A message's blocks, or a group's name or description, break a rule.
    BadContent = "bad_content",
    /// No such conversation or message, or none the asker may see: the two
    /// are never told apart, so nobody learns of a conversation by asking.
    NotFound = "not_found",
    /// The message is someone else's.
    NotYours = "not_yours",
    /// Only the group's keeper takes others out of it.
    NotKeeper = "not_keeper",
    /// The message was recalled.
    Recalled = "recalled",
    /// The message was edited as often as one may be.
    TooManyEdits = "too_many_edits",
    /// The message has as many different reactions as one may have.
    TooManyReactions = "too_many_reactions",
    /// Too many members for one conversation.
    TooManyMembers = "too_many_members",
    /// A direct conversation is between its two dots, and stays so.
    Direct = "direct",
    /// The id was used already, for something else.
    Conflict = "conflict",
    /// Two dots that may not be in one conversation, by the host's rules, or
    /// one that does not exist: the two are not told apart.
    Unreachable = "unreachable",
    /// What was asked does not go together, or a cursor is not chat's.
    BadRequest = "bad_request",
    /// A cursor is from later than anything the logs hold: they were put
    /// back from a copy. What the asker has may never have been; it reads
    /// everything again.
    ResumeExpired = "resume_expired",
    /// The asker follows from too many places at once, and this one was
    /// closed for a newer; or sends and fetches too many files at once, and
    /// this one waits until another is done. Said by the host, which alone
    /// keeps count.
    TooManyStreams = "too_many_streams",
    /// The bytes of a file are not here: it was never sent to this
    /// conversation, or so long before the message that it was removed.
    /// Sent again, it is there.
    NoFile = "no_file",
    /// The file is larger than one may be.
    TooLarge = "too_large",
    /// There is too little room left where files are kept to take one more.
    /// Said by the host. Messages without a file are still taken.
    NoRoom = "no_room",
    /// Chat's own storage failed. Asked again under the same id, a write is
    /// still written once.
    Storage = "storage",
}
