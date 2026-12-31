//! How deep structures may nest.

use std::num::NonZeroUsize;

use super::{Core, Frame, Halt, Open};
use crate::{Nesting, ReadError};

/// How many structures may be open at once, and how deep triple terms may be.
#[derive(Clone, Copy)]
pub(in crate::read) struct NestingLimits {
    /// Property lists, collections, reified triples and annotations: each is
    /// a node in the statements around it, and takes one frame.
    pub(in crate::read) nodes: usize,
    /// Triple terms, as written and as the statements that are read hold them.
    pub(in crate::read) triples: usize,
    /// The bytes of the terms that all of these hold together.
    pub(in crate::read) text: usize,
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

    /// The defaults for tokens of at most `token_bytes`.
    pub(super) fn new(token_bytes: NonZeroUsize) -> Self {
        let text = token_bytes.get().saturating_mul(Self::HELD_TOKENS);
        Self {
            nodes: Self::NODES,
            triples: Self::DEFAULT_TRIPLES,
            text: text.max(Self::HELD_BYTES),
        }
    }
}

impl Core {
    pub(in crate::read) const fn nesting_mut(&mut self) -> &mut NestingLimits {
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
        let bytes = frame.terms().map(|term| self.store.text_bytes(term)).sum();
        self.hold(bytes)?;
        self.frames.push(Open { frame, bytes });
        Ok(())
    }

    /// Count `bytes` of terms that a structure holds until it closes.
    #[inline]
    pub(super) fn hold(&mut self, bytes: usize) -> Result<(), Halt> {
        self.store.tidy();
        self.held_bytes = self.held_bytes.saturating_add(bytes);
        if self.held_bytes > self.nesting.text {
            return Err(self.too_much_text());
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn too_much_text(&self) -> Halt {
        let limit = self.nesting.text;
        ReadError::NestedTextLimit { limit }.into()
    }

    /// Close the innermost structure.
    #[inline]
    pub(super) fn close(&mut self) -> Option<Frame> {
        let Open { frame, bytes } = self.frames.pop()?;
        self.held_bytes -= bytes;
        Some(frame)
    }
}
