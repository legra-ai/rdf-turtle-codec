//! The allocations one reader hands to the next.

use super::{core::CoreBuffers, window::WindowBuffers};

/// The buffers of a finished, failed or abandoned reader, for reading
/// another document with [`TurtleReader::with_buffers`].
///
/// They hold no source and nothing of the previous document counts for the
/// next one: its prefixes, base, blank-node scope, language tags and
/// remembered IRIs are dropped or marked empty when the buffers are taken.
///
/// They retain at most the memory budget of the reader they came from, the
/// token queue of about 5 KiB, and about 25 KiB of term text and slots.
///
/// [`TurtleReader::with_buffers`]: crate::TurtleReader::with_buffers
#[derive(Default)]
pub struct ReaderBuffers {
    pub(super) window: WindowBuffers,
    pub(super) core: Option<CoreBuffers>,
}

impl ReaderBuffers {
    /// Buffers that no reader has used yet.
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for ReaderBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderBuffers").finish_non_exhaustive()
    }
}
