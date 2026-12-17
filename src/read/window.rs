//! The reader's input window: buffered bytes and the tokens scanned from
//! them.
//!
//! The window holds a bounded run of input. Its tokens are positions in
//! it, so the parser borrows their text instead of copying it. Only the
//! asynchronous [`Window::refill`] waits for input; everything else works
//! on what is buffered.

mod lexemes;
mod refill;
mod trivia;

pub(crate) use lexemes::{LexemePosition, Lexemes};

use super::{
    lexeme::{Kind, Lexeme},
    scan::{Scan, Scanner},
};
use crate::ReadError;

/// Buffered input and the tokens scanned ahead in it.
pub(crate) struct Window {
    // bounded: the read-ahead, grown only to hold the tokens one parsing
    // step needs, each within the token limit.
    bytes: Vec<u8>,
    /// Bytes `..filled` hold input.
    filled: usize,
    /// Bytes `..scanned` are tokens or trivia already scanned.
    scanned: usize,
    eof: bool,
    /// Scanning stopped inside a comment at the end of the buffered bytes.
    in_comment: bool,
    scanner: Scanner,
    pub(crate) lexemes: Lexemes,
    /// The error a [`Kind::Fail`] token stands for.
    failure: Option<ReadError>,
}

impl Window {
    pub(crate) fn new(read_ahead: usize, limit: usize) -> Self {
        Self {
            bytes: vec![0; read_ahead],
            filled: 0,
            scanned: 0,
            eof: false,
            in_comment: false,
            scanner: Scanner::new(limit),
            lexemes: Lexemes::new(),
            failure: None,
        }
    }

    /// The text of `lexeme`.
    pub(crate) fn bytes(&self, lexeme: &Lexeme) -> &[u8] {
        &self.bytes[lexeme.text()]
    }

    /// The text of `lexeme`, which the scanner checked to be UTF-8.
    pub(crate) fn text(&self, lexeme: &Lexeme) -> &str {
        let bytes = self.bytes(lexeme);
        // SAFETY: every token with text was validated as UTF-8 when it was
        // scanned, and token boundaries fall between scalars.
        unsafe { std::str::from_utf8_unchecked(bytes) }
    }

    /// The error behind a [`Kind::Fail`] token.
    pub(crate) fn take_failure(&mut self) -> ReadError {
        self.failure.take().unwrap_or(ReadError::Stopped)
    }

    /// Scan tokens from the buffered bytes until the queue is full, the
    /// bytes end inside a token, or scanning ends.
    pub(crate) fn scan(&mut self) {
        while !self.lexemes.is_full() && self.failure.is_none() && !self.ended() {
            if !self.skip_trivia() {
                return;
            }
            if self.scanned == self.filled {
                if self.eof {
                    self.lexemes.push(Lexeme::bare(Kind::End, self.scanned));
                }
                return;
            }
            match self
                .scanner
                .scan(&self.bytes[..self.filled], self.scanned, self.eof)
            {
                Scan::Token(lexeme, next) => {
                    self.lexemes.push(lexeme);
                    self.scanned = next;
                }
                Scan::More => return,
                Scan::Fail(error) => {
                    self.failure = Some(error);
                    self.lexemes.push(Lexeme::bare(Kind::Fail, self.scanned));
                }
            }
        }
    }

    /// Whether the last queued token ends scanning.
    fn ended(&self) -> bool {
        self.lexemes.len() > 0
            && self
                .lexemes
                .get(self.lexemes.len() - 1)
                .is_some_and(|lexeme| matches!(lexeme.kind, Kind::End | Kind::Fail))
    }

    /// Whether the parser can take a whole step from the scanned tokens.
    pub(crate) fn ready(&self) -> bool {
        self.ended() || self.lexemes.suffice()
    }
}
