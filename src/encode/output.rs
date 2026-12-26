//! The place of one item in the caller's buffer.

use crate::WriteError;

/// The caller's buffer, and where the item at hand starts in it.
pub(super) struct ItemOutput<'a> {
    text: &'a mut Vec<u8>,
    start: usize,
}

impl<'a> ItemOutput<'a> {
    /// An item right behind `text`.
    #[inline(always)]
    pub(super) const fn after(text: &'a mut Vec<u8>) -> Self {
        let start = text.len();
        Self { text, start }
    }

    /// The buffer without what the item has so far.
    #[inline(always)]
    pub(super) fn restart(&mut self) -> &mut Vec<u8> {
        self.text.truncate(self.start);
        self.text
    }

    /// Leave no part of a refused item in the buffer.
    #[inline(always)]
    pub(super) fn keep_if(&mut self, encoded: Result<(), WriteError>) -> Result<(), WriteError> {
        if encoded.is_err() {
            self.text.truncate(self.start);
        }
        encoded
    }
}
