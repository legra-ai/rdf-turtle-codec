//! What a parse core leaves for the next document.

use super::{Core, Frame};
use crate::{read_store::TermStore, read_vocabulary::Vocabulary};

/// The allocations of a [`Core`], emptied of its document.
pub(in crate::read) struct CoreBuffers {
    // bounded: at most `CoreBuffers::FRAMES`; always empty.
    pub(super) frames: Vec<Frame>,
    /// Constants, the same for every document.
    pub(super) vocabulary: Vocabulary,
    pub(super) store: TermStore,
    pub(super) scratch: String,
}

impl CoreBuffers {
    /// The longest scratch text worth keeping.
    const SCRATCH_BYTES: usize = 1024;
    /// The most frames worth keeping room for.
    const FRAMES: usize = 64;

    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            vocabulary: Vocabulary::new(),
            store: TermStore::new(),
            scratch: String::new(),
        }
    }
}

impl Core {
    /// Drop the document's state and keep the allocations.
    pub(in crate::read) fn into_buffers(self) -> CoreBuffers {
        let mut frames = self.frames;
        frames.clear();
        if frames.capacity() > CoreBuffers::FRAMES {
            frames = Vec::new();
        }
        let mut scratch = self.scratch;
        scratch.clear();
        if scratch.capacity() > CoreBuffers::SCRATCH_BYTES {
            scratch = String::new();
        }
        CoreBuffers {
            frames,
            vocabulary: self.vocabulary,
            store: self.store.emptied(),
            scratch,
        }
    }
}
