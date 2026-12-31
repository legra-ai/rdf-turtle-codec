//! The reader's input window: buffered bytes and the tokens scanned from
//! them.
//!
//! The window holds a bounded run of input. Its tokens are positions in
//! it, so the parser borrows their text instead of copying it. Only the
//! asynchronous [`Window::refill`] waits for input; everything else works
//! on what is buffered.

#[cfg(feature = "document-writer")]
mod capture;
mod lexemes;
mod mark;
#[cfg(not(feature = "document-writer"))]
mod no_capture;
mod place;
mod plan;
mod refill;
mod trivia;
mod unfinished;

use std::io;

#[cfg(feature = "document-writer")]
pub(crate) use capture::{Capture, ScannedComment};
pub(crate) use lexemes::{LexemePosition, Lexemes};
use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};
#[cfg(not(feature = "document-writer"))]
use no_capture::Capture;
use place::Places;
use plan::WindowPlan;
use unfinished::Unfinished;

use super::{
    Comments,
    lexeme::{Kind, Lexeme},
    scan::{Scan, Scanner},
};
use crate::ReadError;

/// Buffered input and the tokens scanned ahead in it.
pub(crate) struct Window {
    // bounded: the planned size, grown beyond it only to hold the tokens
    // one parsing step needs, each within the token limit.
    bytes: Vec<u8>,
    plan: WindowPlan,
    /// Bytes `..filled` hold input.
    filled: usize,
    /// Bytes `..scanned` are tokens or trivia already scanned.
    scanned: usize,
    eof: bool,
    /// The start of the document was seen, with its byte order mark if it
    /// has one.
    begun: bool,
    /// Scanning stopped inside a comment at the end of the buffered bytes.
    in_comment: bool,
    comments: Comments,
    /// The comments themselves, for a caller that wants them.
    pub(super) capture: Option<Box<Capture>>,
    scanner: Scanner,
    pub(crate) lexemes: Lexemes,
    places: Places,
    /// The error a [`Kind::Fail`] token stands for.
    failure: Option<ReadError>,
    /// The source failed while input was read ahead. It is reported once the
    /// parser needs more than the buffered bytes.
    source_failure: Option<io::Error>,
    /// The end of input or a failure is queued: scanning is over.
    ended: bool,
    /// Scanning stopped because the queue was full, not for want of input.
    unscanned: bool,
    /// The token that the buffered bytes end in.
    unfinished: Unfinished,
}

/// The tokens that the parser has not taken, as far as they decide whether a
/// step can run.
#[derive(PartialEq, Eq)]
pub(super) struct Ahead {
    tokens: usize,
    /// The last one, and whether more input could change it.
    last: Option<(Kind, bool)>,
    /// Whether the queue was too short for the buffered bytes.
    unscanned: bool,
}

/// The allocations of a [`Window`].
#[derive(Default)]
pub(super) struct WindowBuffers {
    // bounded: the memory budget of the reader it came from.
    bytes: Vec<u8>,
    // bounded: `Lexemes::CAPACITY` tokens.
    lexemes: Vec<Lexeme>,
}

impl Window {
    pub(crate) const DEFAULT_BUDGET: MemoryBudget = WindowPlan::DEFAULT;
    pub(crate) const MINIMUM_BUDGET: MemoryBudget = WindowPlan::MINIMUM;

    /// An empty window; the first refill allocates its bytes.
    pub(super) fn new(limit: usize, buffers: WindowBuffers) -> Self {
        Self {
            bytes: buffers.bytes,
            plan: WindowPlan::new(),
            filled: 0,
            scanned: 0,
            eof: false,
            begun: false,
            in_comment: false,
            comments: Comments::default(),
            capture: None,
            scanner: Scanner::new(limit),
            lexemes: Lexemes::new(buffers.lexemes),
            places: Places::new(),
            failure: None,
            source_failure: None,
            ended: false,
            unscanned: false,
            unfinished: Unfinished::default(),
        }
    }

    pub(super) const fn comments(&self) -> Comments {
        self.comments
    }

    pub(super) fn set_budget(&mut self, budget: MemoryBudget) -> Result<(), MemoryBudgetError> {
        self.plan.set_budget(budget)
    }

    pub(super) fn set_hint(&mut self, hint: LengthHint) {
        self.plan.set_hint(hint);
    }

    pub(super) fn into_buffers(self) -> WindowBuffers {
        let mut bytes = self.bytes;
        if bytes.len() > self.plan.max() {
            bytes.truncate(self.plan.max());
            bytes.shrink_to_fit();
        }
        WindowBuffers {
            bytes,
            lexemes: self.lexemes.into_items(),
        }
    }

    /// Triple terms may nest `levels` deep.
    pub(super) fn allow_triple_terms(&mut self, levels: usize) {
        self.lexemes.allow_triple_terms(levels);
    }

    /// Scan on in the bytes a full queue left unscanned, for a step that the
    /// queue does not hold in full. Returns whether that queued a token.
    pub(super) fn scan_on(&mut self) -> bool {
        if !std::mem::take(&mut self.unscanned) {
            return false;
        }
        if self.lexemes.is_full() {
            self.lexemes.grow();
        }
        let queued = self.lexemes.len();
        self.scan();
        self.lexemes.len() > queued
    }

    /// The text of `lexeme`.
    #[inline]
    pub(crate) fn bytes(&self, lexeme: &Lexeme) -> &[u8] {
        &self.bytes[lexeme.text()]
    }

    /// The text of `lexeme`, which the scanner checked to be UTF-8.
    #[inline]
    pub(crate) fn text(&self, lexeme: &Lexeme) -> &str {
        let bytes = self.bytes(lexeme);
        // SAFETY: every token with text was validated as UTF-8 when it was
        // scanned, and token boundaries fall between scalars.
        unsafe { std::str::from_utf8_unchecked(bytes) }
    }

    /// The error behind a [`Kind::Fail`] token.
    #[cold]
    pub(crate) fn take_failure(&mut self) -> ReadError {
        self.fail_at_front();
        self.failure.take().unwrap_or(ReadError::Stopped)
    }

    /// Scan tokens from the buffered bytes until the queue is full, the
    /// bytes end inside a token, or scanning ends.
    pub(crate) fn scan(&mut self) {
        self.scan_tokens();
        self.places.scanned(&self.bytes, self.scanned);
    }

    fn scan_tokens(&mut self) {
        if !self.begun && !self.begin() {
            return;
        }
        if self.unfinished.is_some() {
            let token = &self.bytes[self.scanned..self.filled];
            if !self.unfinished.is_due(token, self.scanner.limit()) && !self.eof {
                return;
            }
            self.unfinished = Unfinished::default();
        }
        while !self.ended && !self.lexemes.is_full() {
            if !self.skip_trivia() {
                return;
            }
            if self.scanned == self.filled {
                if self.eof {
                    self.capture_token(0..0);
                    self.lexemes.push(Lexeme::bare(Kind::End, self.scanned));
                    self.ended = true;
                }
                return;
            }
            match self
                .scanner
                .scan(&self.bytes[..self.filled], self.scanned, self.eof)
            {
                Scan::Token(lexeme, next) => {
                    self.capture_token(lexeme.text());
                    self.lexemes.push(lexeme);
                    self.scanned = next;
                }
                // Whatever the token is, the window does not grow for one
                // that is over the limit.
                Scan::More => match self.scanner.check_open(self.filled - self.scanned) {
                    Ok(()) => {
                        self.unfinished = Unfinished::new(&self.bytes[self.scanned..self.filled]);
                        return;
                    }
                    Err(error) => self.fail(error),
                },
                Scan::Fail(error) => self.fail(*error),
            }
        }
        self.unscanned = !self.ended;
    }

    /// Scanning ends with `error`, for the parser to find.
    #[cold]
    fn fail(&mut self, error: ReadError) {
        self.failure = Some(error);
        self.capture_token(0..0);
        self.lexemes.push(Lexeme::bare(Kind::Fail, self.scanned));
        self.ended = true;
    }

    #[inline]
    pub(super) fn capture_token(&mut self, text: std::ops::Range<usize>) {
        if let Some(capture) = &mut self.capture {
            capture.token(&self.bytes[text]);
        }
    }

    /// What there is for a step: while it is the same, a step that stalled
    /// stalls again.
    pub(super) fn ahead(&self) -> Ahead {
        Ahead {
            tokens: self.lexemes.len(),
            last: self.lexemes.last().map(|last| (last.kind, last.open)),
            unscanned: self.unscanned,
        }
    }

    /// Whether the parser can take a whole step from the scanned tokens.
    #[inline]
    pub(crate) fn ready(&self) -> bool {
        self.ended || self.lexemes.suffice()
    }
}
