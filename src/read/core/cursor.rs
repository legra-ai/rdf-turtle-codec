//! Taking and peeking tokens during a step.

use super::Halt;
use crate::read::{
    lexeme::{Kind, Lexeme},
    window::Window,
};

impl Window {
    /// The next token, without taking it. `[` and `]` with only whitespace
    /// or comments between them are one anonymous blank node.
    #[inline]
    pub(super) fn peek(&mut self) -> Result<Lexeme, Halt> {
        let first = *self.lexemes.get(0).ok_or(Halt::Stall)?;
        match first.kind {
            Kind::Fail => Err(self.take_failure().into()),
            Kind::Symbol(b'[') => {
                let second = self.lexemes.get(1).ok_or(Halt::Stall)?;
                if second.is_symbol(b']') {
                    Ok(Lexeme::bare(Kind::AnonymousBlank, first.start()))
                } else {
                    Ok(first)
                }
            }
            _ => Ok(first),
        }
    }

    /// Take the next token. The end of input is taken again and again.
    #[inline]
    pub(super) fn take(&mut self) -> Result<Lexeme, Halt> {
        let lexeme = self.peek()?;
        match lexeme.kind {
            Kind::End => self.fail_at_front(),
            Kind::AnonymousBlank => self.lexemes.advance_pair(),
            _ => self.lexemes.advance(),
        }
        Ok(lexeme)
    }

    /// Take a token where a number may stand, so a `.` that more input
    /// could turn into a decimal waits for it.
    #[inline]
    pub(super) fn take_object(&mut self) -> Result<Lexeme, Halt> {
        self.check_open(b'.')?;
        self.take()
    }

    /// Peek where a number may stand; see [`Window::take_object`].
    #[inline]
    pub(super) fn peek_object(&mut self) -> Result<Lexeme, Halt> {
        self.check_open(b'.')?;
        self.peek()
    }

    /// Take a token where `{|` may stand, so a `{` waits for its next byte.
    #[inline]
    pub(super) fn take_separator(&mut self) -> Result<Lexeme, Halt> {
        self.check_open(b'{')?;
        self.take()
    }

    /// Take `)>>`, waiting for the rest of an open `)`.
    pub(super) fn take_triple_close(&mut self) -> Result<Lexeme, Halt> {
        self.check_open(b')')?;
        self.take()
    }

    /// Stall at an open `symbol` that more input could extend.
    #[inline]
    fn check_open(&self, symbol: u8) -> Result<(), Halt> {
        match self.lexemes.get(0) {
            Some(lexeme) if lexeme.open && lexeme.is_symbol(symbol) => Err(Halt::Stall),
            _ => Ok(()),
        }
    }
}
