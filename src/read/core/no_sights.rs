//! Stands in for the sights of the parser where the feature that reads
//! comments is off.

use super::{Core, Halt};
use crate::read_store::TermId;

type Seen = Result<(), Halt>;
type Statement<'a> = (&'a TermId, Option<&'a TermId>, &'a TermId);

#[expect(
    clippy::unused_self,
    clippy::unnecessary_wraps,
    reason = "the same calls as with the feature"
)]
impl Core {
    pub(super) const fn undo_sights(&self) {}

    #[inline]
    pub(in crate::read) const fn place_comments<T>(&self, _: Option<&mut T>) {}

    #[inline]
    pub(super) const fn saw_subject(&self, _: u64, _: &TermId) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn saw_property(&self, _: u64, _: &TermId, _: &TermId) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn saw_value(&self, _: u64, _: Statement<'_>) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn opened_value(&self, _: u64, _: Statement<'_>) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn closed_value(&self, _: u64, _: Statement<'_>) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn opened_nested(&self, _: u64, _: bool) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn ended(&self, _: u64, _: &TermId) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn opened_graph(&self, _: u64, _: Option<&TermId>) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn closed_graph(&self, _: u64) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn saw_directive(&self, _: u64, _: Option<&str>) -> Seen {
        Ok(())
    }

    #[inline]
    pub(super) const fn finished(&self, _: u64) -> Seen {
        Ok(())
    }
}
