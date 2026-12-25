//! How deep structures may nest.

use super::{Core, Frame, Halt};
use crate::{Nesting, ReadError};

/// How many structures may be open at once, and how deep triple terms may be.
#[derive(Clone, Copy)]
pub(in crate::read) struct NestingLimits {
    /// Property lists, collections, reified triples and annotations: each is
    /// a node in the statements around it, and takes one frame.
    pub(in crate::read) nodes: usize,
    /// Triple terms, as written and as the statements that are read hold them.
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

    /// The least bound on the text of the terms that open structures hold:
    /// over 400 bytes for each of the default levels.
    const HELD_BYTES: usize = 4 << 20;
    /// The longest terms of which any combination may be held.
    const HELD_TOKENS: usize = 32;
    /// The outermost structures, whose terms are not counted: they are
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

    /// Whether another structure may open inside the open ones.
    #[inline]
    pub(super) fn check_open(&self) -> Result<(), Halt> {
        if self.frames.len() >= self.nesting.nodes {
            return Err(Self::too_deep(Nesting::Nodes, self.nesting.nodes));
        }
        Ok(())
    }

    /// Whether a triple term may stand inside `outer` other triple terms.
    #[inline]
    pub(super) fn check_triple_term(&self, outer: usize) -> Result<(), Halt> {
        if outer >= self.nesting.triples {
            return Err(Self::too_deep(Nesting::Triples, self.nesting.triples));
        }
        Ok(())
    }

    /// Open a structure. It holds terms, which short prefixed names can make
    /// long, so their total is bounded.
    #[inline]
    pub(super) fn open(&mut self, frame: Frame) -> Result<(), Halt> {
        if self.frames.len() >= NestingLimits::UNCOUNTED {
            self.hold(&frame)?;
        }
        self.frames.push(frame);
        Ok(())
    }

    /// Count the terms that `frame` holds.
    #[inline(never)]
    fn hold(&mut self, frame: &Frame) -> Result<(), Halt> {
        self.held_bytes += self.frame_bytes(frame);
        let tokens = self.limits.token_bytes.get();
        let limit = tokens
            .saturating_mul(NestingLimits::HELD_TOKENS)
            .max(NestingLimits::HELD_BYTES);
        if self.held_bytes > limit {
            return Err(ReadError::NestedTextLimit { limit }.into());
        }
        Ok(())
    }

    /// The text of the terms that `frame` holds.
    fn frame_bytes(&self, frame: &Frame) -> usize {
        frame.terms().map(|term| self.store.text_bytes(term)).sum()
    }

    /// Close the innermost structure.
    #[inline]
    pub(super) fn close(&mut self) -> Option<Frame> {
        let frame = self.frames.pop()?;
        if self.frames.len() >= NestingLimits::UNCOUNTED {
            self.held_bytes -= self.frame_bytes(&frame);
        }
        Some(frame)
    }
}
