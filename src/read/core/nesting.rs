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
    /// The deepest triple term that `rdf-structural-model` decodes and walks.
    pub(in crate::read) const DEFAULT_TRIPLES: usize = 32;
    /// As deep as the N-Triples and RDF/XML codecs go. Triple terms are values
    /// that own their parts, so copying, comparing and dropping them takes
    /// stack for every level, and this many fit a 2 MiB stack.
    pub(in crate::read) const MOST_TRIPLES: usize = 128;

    /// The least bound on the predicates that open property lists and
    /// collections hold: over 400 bytes for each of the default levels.
    const HELD_BYTES: usize = 4 << 20;
    /// The longest predicates of which any combination may be held.
    const HELD_TOKENS: usize = 32;
    /// The outermost structures, whose predicates are not counted: they are
    /// few, and hardly any document nests deeper.
    const UNCOUNTED: usize = 64;

    pub(in crate::read) const DEFAULT: Self = Self {
        nodes: Self::NODES,
        triples: Self::DEFAULT_TRIPLES,
    };
}

impl Core {
    pub(in crate::read) fn nesting_mut(&mut self) -> &mut NestingLimits {
        &mut self.nesting
    }

    #[cold]
    #[inline(never)]
    fn too_deep(nesting: Nesting, limit: usize) -> Halt {
        ReadError::NestingLimit { nesting, limit }.into()
    }

    /// Whether another property list or collection may open.
    #[inline]
    pub(super) fn check_nodes(&self) -> Result<(), Halt> {
        if self.frames.len() - self.open_triples >= self.nesting.nodes {
            return Err(Self::too_deep(Nesting::Nodes, self.nesting.nodes));
        }
        Ok(())
    }

    /// Open a property list or a collection. Its parent holds a predicate,
    /// which a short prefixed name can make long, so the total is bounded.
    #[inline]
    pub(super) fn open_node(&mut self, frame: Frame) -> Result<(), Halt> {
        if self.frames.len() >= NestingLimits::UNCOUNTED {
            self.hold(&frame)?;
        }
        self.frames.push(frame);
        Ok(())
    }

    /// Count the predicate that leads to `frame`.
    #[inline(never)]
    fn hold(&mut self, frame: &Frame) -> Result<(), Halt> {
        self.held_bytes += self.parent_bytes(frame);
        let tokens = self.limits.token_bytes.get();
        let limit = tokens
            .saturating_mul(NestingLimits::HELD_TOKENS)
            .max(NestingLimits::HELD_BYTES);
        if self.held_bytes > limit {
            return Err(ReadError::NestedTextLimit { limit }.into());
        }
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
    #[inline]
    pub(super) fn check_triples(&self, inner: usize) -> Result<(), Halt> {
        if self.open_triples + inner >= self.nesting.triples {
            return Err(Self::too_deep(Nesting::Triples, self.nesting.triples));
        }
        Ok(())
    }

    /// Open a reified triple or an annotation.
    #[inline]
    pub(super) fn open_triple(&mut self, frame: Frame) {
        self.open_triples += 1;
        self.frames.push(frame);
    }

    /// Close the innermost structure.
    #[inline]
    pub(super) fn close(&mut self) -> Option<Frame> {
        let frame = self.frames.pop()?;
        match &frame {
            Frame::Annotation(_) | Frame::Reified(_) => self.open_triples -= 1,
            node if self.frames.len() >= NestingLimits::UNCOUNTED => {
                self.held_bytes -= self.parent_bytes(node);
            }
            Frame::PropertyList { .. } | Frame::Collection { .. } => {}
        }
        Some(frame)
    }
}
