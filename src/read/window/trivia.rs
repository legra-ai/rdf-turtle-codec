//! Whitespace and comments between tokens.

use super::{Kind, Lexeme, Window};
use crate::ReadError;

impl Window {
    /// Skip whitespace and comments. Returns `false` when the buffered bytes
    /// end inside a comment, whose rest is skipped once it is read.
    pub(super) fn skip_trivia(&mut self) -> bool {
        loop {
            if self.in_comment && !self.skip_comment() {
                return false;
            }
            let blank = self.bytes[self.scanned..self.filled]
                .iter()
                .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
                .unwrap_or(self.filled - self.scanned);
            self.scanned += blank;
            if self.scanned == self.filled || self.bytes[self.scanned] != b'#' {
                return true;
            }
            self.in_comment = true;
        }
    }

    /// Skip the comment the scanner is in, up to its line break. Returns
    /// whether it ended within the buffered bytes.
    fn skip_comment(&mut self) -> bool {
        let rest = &self.bytes[self.scanned..self.filled];
        let (body, ended) = match memchr::memchr2(b'\n', b'\r', rest) {
            Some(end) => (&rest[..end], true),
            None => (rest, self.eof),
        };
        let valid = match std::str::from_utf8(body) {
            Ok(_) => body.len(),
            // A scalar cut at the end of the buffered bytes completes later.
            Err(error) if error.error_len().is_none() && !ended => error.valid_up_to(),
            Err(_) => {
                self.failure = Some(ReadError::Syntax("UTF-8 comment"));
                self.lexemes.push(Lexeme::bare(Kind::Fail, self.scanned));
                self.ended = true;
                return false;
            }
        };
        self.scanned += valid;
        self.in_comment = !ended;
        ended
    }
}
