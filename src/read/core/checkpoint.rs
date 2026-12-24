//! Undoing a step that ran out of tokens.

use iri_namespace::PrefixMap;

use super::{Continuation, Core, Frame, NestedParent};
use crate::{
    read::{
        lexeme::Lexeme,
        window::{LexemePosition, Window},
    },
    read_iris::IriMemory,
    read_store::{StoreCheckpoint, TermId},
};

/// The core's state before a step, to return to if the step stalls.
///
/// A step closes at most one structure per token, so only that many of the
/// innermost frames and their terms are copied, however many are open.
pub(in crate::read) struct Checkpoint {
    anonymous_count: u64,
    statements: u64,
    prefixes: PrefixMap,
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    /// The frames below `innermost`, which the step leaves alone.
    outer: usize,
    // bounded: at most the tokens scanned ahead.
    innermost: Vec<Frame>,
    open_triples: usize,
    held_bytes: usize,
    store: StoreCheckpoint,
    iris: IriMemory,
    pending: Option<Lexeme>,
    position: LexemePosition,
}

impl Core {
    pub(in crate::read) fn checkpoint(&mut self, window: &Window) -> Checkpoint {
        let outer = self.frames.len().saturating_sub(window.lexemes.len());
        let innermost = &self.frames[outer..];
        let reachable = innermost
            .iter()
            .flat_map(Frame::terms)
            .chain(self.next.iter().flat_map(Continuation::terms))
            .chain(self.graph.iter().flatten());
        Checkpoint {
            anonymous_count: self.anonymous_count,
            statements: self.statements,
            prefixes: self.prefixes.clone(),
            store: self.store.checkpoint(reachable),
            graph: self.graph.clone(),
            next: self.next.clone(),
            outer,
            innermost: innermost.to_vec(),
            open_triples: self.open_triples,
            held_bytes: self.held_bytes,
            iris: self.iris.clone(),
            pending: self.pending,
            position: window.lexemes.position(),
        }
    }

    pub(in crate::read) fn restore(&mut self, checkpoint: Checkpoint, window: &mut Window) {
        self.undo_sights();
        self.anonymous_count = checkpoint.anonymous_count;
        self.statements = checkpoint.statements;
        self.prefixes = checkpoint.prefixes;
        self.graph = checkpoint.graph;
        self.next = checkpoint.next;
        self.frames.truncate(checkpoint.outer);
        self.frames.extend(checkpoint.innermost);
        self.open_triples = checkpoint.open_triples;
        self.held_bytes = checkpoint.held_bytes;
        self.store.restore(checkpoint.store);
        self.iris = checkpoint.iris;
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
    fn terms(&self) -> impl Iterator<Item = &TermId> {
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

impl Continuation {
    /// Every term the continuation holds.
    fn terms(&self) -> impl Iterator<Item = &TermId> {
        let (own, parent) = match self {
            Self::Annotation([subject, predicate, object], reifier) => (
                [
                    Some(subject),
                    Some(predicate),
                    Some(object),
                    reifier.as_ref(),
                ],
                None,
            ),
            Self::Predicate(subject) | Self::PredicateList(subject) => {
                ([Some(subject), None, None, None], None)
            }
            Self::Object(subject, predicate) => {
                ([Some(subject), Some(predicate), None, None], None)
            }
            Self::ReturnValue(parent, value) => ([Some(value), None, None, None], Some(parent)),
            Self::CollectionMember | Self::CollectionRest | Self::ReifiedSubject => {
                ([None; 4], None)
            }
        };
        own.into_iter()
            .flatten()
            .chain(parent.into_iter().flat_map(NestedParent::terms))
    }
}
