//! The scanner: one token at a time from the buffered bytes, never waiting.
//!
//! A [`Scanner`] looks at the bytes the window holds and either recognises
//! the whole token at their front, reports that the token runs past them
//! ([`Scan::More`]), or fails. It keeps no state between tokens, so a token
//! that needs more input is scanned again once the window has more of it.
//! Bodies are validated here, once: UTF-8, name grammars, numbers.

mod classes;
mod names;
mod numbers;
mod quoted;
mod symbols;
#[cfg(test)]
mod tests;

use self::classes::Start;
use super::lexeme::{Kind, Lexeme};
use crate::ReadError;

/// The outcome of scanning at one position.
pub(super) enum Scan {
    /// A token and the position after it.
    Token(Lexeme, usize),
    /// The token runs past the buffered bytes.
    More,
    /// Boxed so that a scan result stays small.
    Fail(Box<ReadError>),
}

impl Scan {
    pub(super) fn fail(error: ReadError) -> Self {
        Self::Fail(Box::new(error))
    }
}

/// Recognises tokens in a byte window. `limit` bounds a token's text.
pub(super) struct Scanner {
    limit: usize,
}

/// The bytes after a token's start, the end of input, and the token
/// limit: what every scanning rule looks at.
pub(super) struct Rest<'a> {
    bytes: &'a [u8],
    at: usize,
    eof: bool,
    limit: usize,
}

impl Scanner {
    /// The most delimiters that a token has around its text, those of a
    /// long string.
    const DELIMITERS: usize = 6;

    pub(super) fn new(limit: usize) -> Self {
        Self { limit }
    }

    /// The failure of a token of which `length` bytes do not hold the end,
    /// if they are more than any token may have.
    pub(super) fn check_open(&self, length: usize) -> Result<(), ReadError> {
        if length > self.limit.saturating_add(Self::DELIMITERS) {
            return Err(ReadError::TokenLimit { limit: self.limit });
        }
        Ok(())
    }

    pub(super) const fn limit(&self) -> usize {
        self.limit
    }

    /// The token starting at `at`, which is not whitespace or a comment.
    #[inline]
    pub(super) fn scan(&self, bytes: &[u8], at: usize, eof: bool) -> Scan {
        let rest = Rest {
            bytes: &bytes[at..],
            at,
            eof,
            limit: self.limit,
        };
        let first = rest.bytes[0];
        match Start::of(first) {
            Start::Name => rest.name(),
            Start::Angle => rest.angle(),
            Start::Quote => rest.quoted(first),
            Start::Symbol => rest.symbol(first),
            Start::Number => rest.number(),
            Start::Dot => rest.dot(),
            Start::At => rest.at_word(),
            Start::Underscore => match rest.byte(1) {
                Ok(Some(b':')) => rest.blank(),
                Ok(_) => rest.name(),
                Err(more) => more,
            },
        }
    }
}

impl Rest<'_> {
    /// The byte at `offset`; `Err` when the window ends first: more input,
    /// or end of input (`Ok(None)`).
    #[inline]
    fn byte(&self, offset: usize) -> Result<Option<u8>, Scan> {
        match self.bytes.get(offset) {
            Some(&byte) => Ok(Some(byte)),
            None if self.eof => Ok(None),
            None => Err(Scan::More),
        }
    }

    /// A token spanning `range` of the rest, ending at `consumed`.
    #[inline(always)]
    fn token(&self, kind: Kind, range: std::ops::Range<usize>, consumed: usize) -> Scan {
        Scan::Token(
            Lexeme::new(kind, self.at + range.start..self.at + range.end),
            self.at + consumed,
        )
    }

    #[inline(always)]
    fn bare(&self, kind: Kind, consumed: usize) -> Scan {
        Scan::Token(Lexeme::bare(kind, self.at), self.at + consumed)
    }

    fn too_long(&self) -> Scan {
        Scan::fail(ReadError::TokenLimit { limit: self.limit })
    }

    /// Whether `bytes` is UTF-8, checking ASCII first.
    fn utf8(bytes: &[u8]) -> bool {
        bytes.is_ascii() || std::str::from_utf8(bytes).is_ok()
    }
}
