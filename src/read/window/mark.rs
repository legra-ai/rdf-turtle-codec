//! The byte order mark that some editors write at the start of a file.

use super::Window;

impl Window {
    /// U+FEFF in UTF-8.
    const BYTE_ORDER_MARK: &[u8] = "\u{FEFF}".as_bytes();

    /// Skip a byte order mark at the very start of the document. It says how
    /// the bytes are encoded and is no character of the document, but it does
    /// count in positions, which are those in the source. Returns `false` when
    /// the buffered bytes end inside what may be one.
    #[cold]
    pub(super) fn begin(&mut self) -> bool {
        let bytes = &self.bytes[..self.filled];
        if bytes.starts_with(Self::BYTE_ORDER_MARK) {
            self.scanned = Self::BYTE_ORDER_MARK.len();
        } else if !self.eof && Self::BYTE_ORDER_MARK.starts_with(bytes) {
            return false;
        }
        self.begun = true;
        true
    }
}
