//! Undoing a step that ran out of tokens.

use super::{Continuation, Core, Frame, NestedParent, Open};
use crate::{
    read::{
        lexeme::Lexeme,
        window::{LexemePosition, Window},
    },
    read_store::TermId,
};

/// The core's state before a step, to return to if the step stalls.
///
/// It holds handles and no text, since a source may deliver a document in
/// pieces of a few bytes and each may need one. A step closes at most one
/// structure per token, so only that many of the innermost frames are copied,
/// however many are open. The terms stay where they are, and the store records
/// who holds them. A directive is the last thing a step does and cannot stall
/// once it changes the prefixes, and what the core remembers of recent IRIs
/// is right after an undone step too.
pub(in crate::read) struct Checkpoint {
    anonymous_count: u64,
    statements: u64,
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    /// The frames below `innermost`, which the step leaves alone.
    outer: usize,
    // bounded: at most the tokens scanned ahead.
    innermost: Vec<Open>,
    held_bytes: usize,
    pending: Option<Lexeme>,
    position: LexemePosition,
}

impl Core {
    pub(in crate::read) fn checkpoint(&mut self, window: &Window) -> Checkpoint {
        let outer = self.frames.len().saturating_sub(window.lexemes.len());
        self.store.record();
        Checkpoint {
            anonymous_count: self.anonymous_count,
            statements: self.statements,
            graph: self.graph.clone(),
            next: self.next.clone(),
            outer,
            innermost: self.frames[outer..].to_vec(),
            held_bytes: self.held_bytes,
            pending: self.pending,
            position: window.lexemes.position(),
        }
    }

    pub(in crate::read) fn restore(&mut self, checkpoint: Checkpoint, window: &mut Window) {
        self.undo_sights();
        self.anonymous_count = checkpoint.anonymous_count;
        self.statements = checkpoint.statements;
        self.graph = checkpoint.graph;
        self.next = checkpoint.next;
        self.frames.truncate(checkpoint.outer);
        self.frames.extend(checkpoint.innermost);
        self.held_bytes = checkpoint.held_bytes;
        self.store.undo();
        self.pending = checkpoint.pending;
        window.lexemes.rewind(checkpoint.position);
    }

    /// Keep a step that ran from a checkpoint.
    pub(in crate::read) fn commit(&mut self) {
        self.store.commit();
    }
}

impl Frame {
    /// Every term the frame holds.
    pub(super) fn terms(&self) -> impl Iterator<Item = &TermId> {
        let (own, parent) = match self {
            Self::Annotation([subject, predicate, object]) => {
                ([Some(subject), Some(predicate), Some(object)], None)
            }
            Self::Reified(parent) => ([None; 3], Some(parent)),
            Self::PropertyList { blank, parent } => ([Some(blank), None, None], Some(parent)),
            Self::Collection { head, cell, parent } => {
                ([Some(head), Some(cell), None], Some(parent))
            }
        };
        own.into_iter()
            .flatten()
            .chain(parent.into_iter().flat_map(NestedParent::terms))
    }
}

impl NestedParent {
    /// Every term the parent holds.
    fn terms(&self) -> impl Iterator<Item = &TermId> {
        match self {
            Self::Object(subject, predicate) | Self::ReifiedObject(subject, predicate) => {
                [Some(subject), Some(predicate)]
            }
            Self::Subject { .. } | Self::CollectionMember | Self::ReifiedSubject => [None; 2],
        }
        .into_iter()
        .flatten()
    }
}

#[cfg(test)]
mod tests;
