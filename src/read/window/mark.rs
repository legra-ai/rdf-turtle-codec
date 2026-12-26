//! The byte order mark that some editors write at the start of a file.

use rdf_winnow::ByteOrderMark;

use super::Window;

impl Window {
    /// Skip a byte order mark at the very start of the document. It counts in
    /// positions, which are those in the source. Returns `false` when the
    /// buffered bytes end inside what may be one.
    #[cold]
    pub(super) fn begin(&mut self) -> bool {
        let skip = ByteOrderMark::skip(&self.bytes[..self.filled], self.eof);
        self.scanned = skip.unwrap_or(self.scanned);
        self.begun = skip.is_some();
        self.begun
    }
}
