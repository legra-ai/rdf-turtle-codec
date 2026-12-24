//! How deep structures may nest.

use super::{Core, Frame, Halt, NestedParent};
use crate::{Nesting, ReadError};

/// How many structures of each kind may be open at once.
#[derive(Clone, Copy)]
pub(in crate::read) struct NestingLimits {
    pub(in crate::read) nodes: usize,
    pub(in crate::read) triples: usize,
}

impl NestingLimits {
    /// Generated OWL takes about three levels per class expression, so this
    /// leaves room for thousands of them inside one another. A level costs a
    /// frame and a few terms on the heap and nothing on the stack.
    pub(in crate::read) const NODES: usize = 10_000;
    /// The deepest triple term that `rdf-structural-model` decodes. Triple
    /// terms are values that own their parts, so copying, comparing and
    /// dropping them takes stack for every level.
    pub(in crate::read) const TRIPLES: usize = 32;

    /// The least bound on the predicates that open property lists and
    /// collections hold: over 400 bytes for each of the default levels.
    const HELD_BYTES: usize = 4 << 20;
    /// The longest predicates of which any combination may be held.
    const HELD_TOKENS: usize = 32;

    pub(in crate::read) const DEFAULT: Self = Self {
        nodes: Self::NODES,
        triples: Self::TRIPLES,
    };
}

impl Core {
    pub(in crate::read) fn nesting_mut(&mut self) -> &mut NestingLimits {
        &mut self.nesting
    }

    /// Whether another property list or collection may open.
    pub(super) fn check_nodes(&self) -> Result<(), Halt> {
        if self.frames.len() - self.open_triples >= self.nesting.nodes {
            return Err(ReadError::NestingLimit {
                nesting: Nesting::Nodes,
                limit: self.nesting.nodes,
            }
            .into());
        }
        Ok(())
    }

    /// Open a property list or a collection. Its parent holds a predicate,
    /// which a short prefixed name can make long, so the total is bounded.
    pub(super) fn open_node(&mut self, frame: Frame) -> Result<(), Halt> {
        let limit = self
            .limits
            .token_bytes
            .get()
            .saturating_mul(NestingLimits::HELD_TOKENS)
            .max(NestingLimits::HELD_BYTES);
        self.held_bytes += self.parent_bytes(&frame);
        if self.held_bytes > limit {
            return Err(ReadError::NestedTextLimit { limit }.into());
        }
        self.frames.push(frame);
        Ok(())
    }

    /// The bytes of the predicate that a property list or a collection is
    /// the object of.
    fn parent_bytes(&self, frame: &Frame) -> usize {
        match frame {
            Frame::PropertyList { parent, .. } | Frame::Collection { parent, .. } => match parent {
                NestedParent::Object(_, predicate) => self.store.iri_bytes(predicate),
                _ => 0,
            },
            Frame::Annotation(_) | Frame::Reified(_) => 0,
        }
    }

    /// Whether another reified triple, annotation or triple term may open
    /// inside the open ones and `inner` further triple terms.
    pub(super) fn check_triples(&self, inner: usize) -> Result<(), Halt> {
        if self.open_triples + inner >= self.nesting.triples {
            return Err(ReadError::NestingLimit {
                nesting: Nesting::Triples,
                limit: self.nesting.triples,
            }
            .into());
        }
        Ok(())
    }

    /// Open a reified triple or an annotation.
    pub(super) fn open_triple(&mut self, frame: Frame) {
        self.open_triples += 1;
        self.frames.push(frame);
    }

    /// Close the innermost structure.
    pub(super) fn close(&mut self) -> Option<Frame> {
        let frame = self.frames.pop()?;
        match &frame {
            Frame::Annotation(_) | Frame::Reified(_) => self.open_triples -= 1,
            node => self.held_bytes -= self.parent_bytes(node),
        }
        Some(frame)
    }
}
