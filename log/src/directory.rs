//! Whom a dot may be with: the host's to say.

use std::future::Future;
use std::pin::Pin;

use crate::id::Dot;
use crate::store::{Answer, StoreError};

/// Whom a dot may be in a conversation with, invite to something, or ask
/// about. The host's to say.
pub trait Directory: Send + Sync {
    /// Two dots that may not be in one conversation, if there are any once
    /// `new` join `there`: one of `new`, and one of either. Nobody may be
    /// with a new one that does not exist, or no longer does. One of `there`
    /// that is gone since keeps nobody out: a group outlives its members.
    ///
    /// Asked when a group is made or grows, and again at everything said: in
    /// a direct conversation of the other, in a group of whoever says it. So
    /// one whose leave is taken away says nothing more to those they are kept
    /// from, and the others in a group go on.
    /// No dot is in both lists, nor twice in one; `new` may be empty.
    fn apart<'a>(&'a self, there: &'a [Dot], new: &'a [Dot]) -> Apart<'a>;

    /// Those of `dots` that are no more: not kept from anyone, but not the
    /// host's any longer. Whoever is left in a group may take them out.
    fn gone<'a>(&'a self, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>>;

    /// Those of `dots` that are gone and whose invitations stand all the same,
    /// until someone takes them over: a company's meeting is still on when
    /// who called it has left. Only what nobody is kept from anyone by may be
    /// said of here. Nobody's, unless the host says otherwise.
    fn left<'a>(&'a self, _: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Those of `dots` that `by` may be with, in no order. One that is not
    /// there is left out as one that may not be: they are not told apart.
    fn reached<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        Box::pin(async move {
            let mut reached = Vec::new();
            for dot in dots {
                let with = std::slice::from_ref(dot);
                if dot == by || self.apart(std::slice::from_ref(by), with).await?.is_none() {
                    reached.push(dot.clone());
                }
            }
            Ok(reached)
        })
    }

    /// Those of `dots` that `by` is kept from: neither is to be shown what
    /// the other wrote. One that is gone is among them where the host cannot
    /// say that they were not.
    fn kept<'a>(&'a self, by: &'a Dot, dots: &'a [Dot]) -> Answer<'a, Vec<Dot>> {
        Box::pin(async move {
            let reached = self.reached(by, dots).await?;
            let mut kept = dots.to_vec();
            kept.retain(|dot| !reached.contains(dot));
            let gone = self.gone(&kept).await?;
            kept.retain(|dot| !gone.contains(dot));
            Ok(kept)
        })
    }
}

/// What a [`Directory`] answers with.
pub type Apart<'a> =
    Pin<Box<dyn Future<Output = Result<Option<(Dot, Dot)>, StoreError>> + Send + 'a>>;
