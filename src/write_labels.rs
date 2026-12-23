//! How the writer labels blank nodes.

/// The label a written blank node gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlankNodeLabels {
    /// Generated from scope and label, so that any two nodes stay distinct.
    Encoded,
    /// The node's own label, for nodes of the writer's scope.
    Preserved,
}
