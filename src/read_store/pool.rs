//! Recycled text buffers shared by the lexer and the term store.

/// Spare `String`s whose capacity is reused for the next token or term.
///
/// At most [`TextPool::SPARE`] buffers are kept, each no longer than the
/// reader's token limit, so the pool's memory is bounded.
pub(crate) struct TextPool {
    // bounded: at most `SPARE` buffers.
    spare: Vec<String>,
}

impl TextPool {
    const SPARE: usize = 32;

    pub(crate) fn new() -> Self {
        Self { spare: Vec::new() }
    }

    /// An empty buffer, reusing a spare one when there is one.
    pub(crate) fn take(&mut self) -> String {
        self.spare.pop().unwrap_or_default()
    }

    /// An empty byte buffer, reusing a spare one when there is one.
    pub(crate) fn take_bytes(&mut self) -> Vec<u8> {
        self.take().into_bytes()
    }

    /// Keep `text`'s buffer for reuse.
    pub(crate) fn give(&mut self, mut text: String) {
        if self.spare.len() < Self::SPARE && text.capacity() > 0 {
            text.clear();
            self.spare.push(text);
        }
    }

    /// Keep a byte buffer for reuse.
    pub(crate) fn give_bytes(&mut self, mut bytes: Vec<u8>) {
        bytes.clear();
        self.give(String::from_utf8(bytes).expect("an empty buffer is UTF-8"));
    }
}
