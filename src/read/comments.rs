//! [`Comments`] — what a reader leaves out.

use rdf_structural_model::DocumentPosition;

/// The comments that a reader has passed over. They are not part of the graph,
/// so a program that writes the document again loses them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    pub(super) count: u64,
    pub(super) first: Option<DocumentPosition>,
}

impl Comments {
    /// The number of comments. A comment goes on to the end of its line.
    #[must_use]
    pub const fn count(self) -> u64 {
        self.count
    }

    /// Where the first one starts.
    #[must_use]
    pub const fn first(self) -> Option<DocumentPosition> {
        self.first
    }
}
