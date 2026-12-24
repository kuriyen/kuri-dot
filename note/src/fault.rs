//! What notes refuse with: a code to match on, a detail for people.

kuri_dot_log::faults! {
    /// The asker may not use notes at all. Said by the host, which alone
    /// knows who asks.
    NotMember = "not_member",
    /// An id breaks its rule.
    BadId = "bad_id",
    /// A title, or an item's text, breaks a rule.
    BadContent = "bad_content",
    /// It would be more than there may be: too long a text, too many items,
    /// too many notes of one dot's, or a note shared with too many.
    TooMuch = "too_much",
    /// No such note, or none the asker may see: they are never told apart.
    /// Or no such item on it.
    NotFound = "not_found",
    /// The asker sees the note, and may not do this with it.
    NotAllowed = "not_allowed",
    /// Someone changed the text after the version the asker saw. It reads it
    /// again and decides again.
    Changed = "changed",
    /// The id was used already, for something else.
    Conflict = "conflict",
    /// Someone the note may not be shared with, by the host's rules, or who
    /// does not exist: the two are not told apart.
    Unreachable = "unreachable",
    /// What was asked does not go together, or a cursor is not one of notes.
    BadRequest = "bad_request",
    /// A cursor is from later than anything the logs hold: they were put
    /// back from a copy. The asker reads everything again.
    ResumeExpired = "resume_expired",
    /// The asker follows from too many places at once, and this one was
    /// closed for a newer. Said by the host, which alone keeps count.
    TooManyStreams = "too_many_streams",
    /// The storage failed. Asked again under the same id, a write is still
    /// written once.
    Storage = "storage",
}
