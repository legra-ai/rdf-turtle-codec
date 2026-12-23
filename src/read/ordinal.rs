//! The number of a statement in its document.

/// Which statement of the document an item came from, counted from zero.
///
/// Every triples statement has its own ordinal, also inside a TriG graph
/// block, and so has every graph block, whose declaration carries it. All
/// triples of one statement share its ordinal: those of its predicate and
/// object lists, property lists, collections, reified triples and
/// annotations. Directives are not counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StatementOrdinal(u64);

impl StatementOrdinal {
    pub(super) const fn new(index: u64) -> Self {
        Self(index)
    }

    /// The ordinal as a number; the first statement has 0.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}
