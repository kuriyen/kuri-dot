//! What calendars refuse with: a code to match on, a detail for people.

kuri_dot_log::faults! {
    /// The asker may not use calendars at all. Said by the host, which alone
    /// knows who asks.
    NotMember = "not_member",
    /// An id breaks its rule.
    BadId = "bad_id",
    /// An event's words, or a calendar's name, break a rule.
    BadContent = "bad_content",
    /// It is no time, or no way to repeat.
    BadTime = "bad_time",
    /// No such calendar, event or time of one, or none the asker may see:
    /// they are never told apart.
    NotFound = "not_found",
    /// The asker sees it, and may not do this with it.
    NotAllowed = "not_allowed",
    /// Someone changed the event after the version the asker saw. It reads
    /// it again and decides again.
    Changed = "changed",
    /// The id was used already, for something else.
    Conflict = "conflict",
    /// More are invited than may be.
    TooManyGuests = "too_many_guests",
    /// Someone who may not be invited or shared with, by the host's rules,
    /// or who does not exist: the two are not told apart.
    Unreachable = "unreachable",
    /// What was asked does not go together, or a cursor is not a calendar's.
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

impl From<crate::when::Bad> for Fault {
    fn from(bad: crate::when::Bad) -> Fault {
        Fault::new(Code::BadTime, bad.0)
    }
}
