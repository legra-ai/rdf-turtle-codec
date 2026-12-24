//! Whitespace and comments between tokens.

use super::{Kind, Lexeme, Window};
use crate::ReadError;

impl Window {
    /// Skip whitespace and comments. Returns `false` when the buffered bytes
    /// end inside a comment, whose rest is skipped once it is read.
    #[inline(always)]
    pub(super) fn skip_trivia(&mut self) -> bool {
        loop {
            if self.in_comment && !self.skip_comment() {
                return false;
            }
            let bytes = &self.bytes[..self.filled];
            let mut at = self.scanned;
            while let Some(&byte) = bytes.get(at) {
                if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                    break;
                }
                at += 1;
            }
            let from = std::mem::replace(&mut self.scanned, at);
            if self.capture.is_some() {
                self.note_space(from);
            }
            let bytes = &self.bytes[..self.filled];
            if bytes.get(at) != Some(&b'#') {
                return true;
            }
            self.in_comment = true;
            self.note_comment();
        }
    }

    /// The scanner is at the start of a comment. Each one is seen once.
    #[cold]
    fn note_comment(&mut self) {
        let scanned = &self.bytes[..self.filled];
        let first = || self.places.of(scanned, self.scanned);
        self.comments.first.get_or_insert_with(first);
        self.comments.count += 1;
        self.capture_start();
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
                self.capture_token(0..0);
                self.lexemes.push(Lexeme::bare(Kind::Fail, self.scanned));
                self.ended = true;
                return false;
            }
        };
        if let Some(capture) = &mut self.capture {
            // SAFETY: these bytes were just checked.
            let text = unsafe { std::str::from_utf8_unchecked(&rest[..valid]) };
            if let Err(error) = capture.text(text, ended) {
                self.failure = Some(error);
                self.capture_token(0..0);
                self.lexemes.push(Lexeme::bare(Kind::Fail, self.scanned));
                self.ended = true;
                return false;
            }
        }
        self.scanned += valid;
        self.in_comment = !ended;
        ended
    }
}
