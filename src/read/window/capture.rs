//! [`Capture`] — the comments in the scanned bytes, with their place among
//! the tokens.

use std::collections::VecDeque;

use rdf_canonical_form::Comment;
use rdf_structural_model::DocumentPosition;

use super::Window;
use crate::ReadError;

/// A comment and the tokens around it. Tokens are numbered from the start of
/// the document.
pub(crate) struct ScannedComment {
    text: String,
    position: DocumentPosition,
    /// The token that comes next.
    pub(crate) before: u64,
    /// The first token of the line, or the last one that ends in it.
    pub(crate) line: u64,
    /// Nothing but white space comes before it on its line.
    pub(crate) is_alone: bool,
    pub(crate) is_detached: bool,
}

impl ScannedComment {
    pub(crate) fn into_comment(self) -> Comment {
        Comment::new(self.text, self.position, self.is_detached)
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + self.text.len()
    }
}

/// Keeps comments until the parser reaches the tokens after them.
pub(crate) struct Capture {
    // bounded: by `limit` bytes.
    scanned: VecDeque<ScannedComment>,
    /// The bytes of `scanned` and `open`.
    held: usize,
    limit: usize,
    /// The comment that is being read.
    open: Option<ScannedComment>,
    /// The tokens scanned so far.
    tokens: u64,
    /// See [`ScannedComment::line`].
    line: u64,
    /// The line breaks since the last token or comment.
    breaks: usize,
    /// The last byte, if that was white space.
    previous: u8,
}

impl Capture {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            scanned: VecDeque::new(),
            held: 0,
            limit,
            open: None,
            tokens: 0,
            line: 0,
            // The first line has nothing before it.
            breaks: 1,
            previous: 0,
        }
    }

    pub(crate) const fn tokens(&self) -> u64 {
        self.tokens
    }

    fn space(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            // `\r\n` is one line break.
            if byte == b'\r' || byte == b'\n' && self.previous != b'\r' {
                self.breaks += 1;
                self.line = self.tokens;
            }
            self.previous = byte;
        }
    }

    /// The comment before this place has an empty line after it.
    fn detach(&mut self) {
        if self.breaks > 1
            && let Some(last) = self.scanned.back_mut()
        {
            // A token since the comment has cleared the line breaks.
            last.is_detached |= last.before == self.tokens;
        }
    }

    pub(super) fn token(&mut self, text: &[u8]) {
        self.detach();
        self.breaks = 0;
        self.previous = 0;
        if memchr::memchr2(b'\n', b'\r', text).is_some() {
            self.line = self.tokens;
        }
        self.tokens += 1;
    }

    /// The last token goes back to the scanner.
    pub(super) const fn untoken(&mut self) {
        self.tokens -= 1;
    }

    pub(super) fn start(&mut self, position: DocumentPosition) {
        self.detach();
        self.open = Some(ScannedComment {
            text: String::new(),
            position,
            before: self.tokens,
            line: self.line,
            is_alone: self.breaks > 0,
            is_detached: false,
        });
        self.held += size_of::<ScannedComment>();
        self.breaks = 0;
        self.previous = 0;
    }

    /// More of the open comment, which `ended` with this.
    pub(super) fn text(&mut self, text: &str, ended: bool) -> Result<(), ReadError> {
        if let Some(open) = &mut self.open {
            open.text.push_str(text);
        }
        self.held += text.len();
        if self.held > self.limit {
            return Err(ReadError::CommentLimit { limit: self.limit });
        }
        if ended {
            self.scanned.extend(self.open.take());
        }
        Ok(())
    }

    /// The next comment, if it comes before the token `at` or an earlier one.
    pub(crate) fn next_before(&mut self, at: u64) -> Option<ScannedComment> {
        self.scanned.front().filter(|it| it.before <= at)?;
        let next = self.scanned.pop_front()?;
        self.held -= next.bytes();
        Some(next)
    }
}

impl Window {
    /// Skip whitespace and keep what it says about the comments around it.
    /// The byte at `self.scanned` is the first one that is not whitespace.
    pub(super) fn note_space(&mut self, from: usize) {
        if let Some(capture) = &mut self.capture {
            capture.space(&self.bytes[from..self.scanned]);
        }
    }

    pub(super) fn capture_start(&mut self) {
        if let Some(capture) = &mut self.capture {
            let scanned = &self.bytes[..self.filled];
            // Without the `#`.
            capture.start(self.places.of_comment(scanned, self.scanned));
            self.scanned += 1;
        }
    }

    /// The number of the token that the parser takes next.
    #[inline]
    pub(crate) fn number(&self) -> u64 {
        let ahead = self.lexemes.len() as u64;
        self.capture.as_ref().map_or(0, |it| it.tokens() - ahead)
    }
}
