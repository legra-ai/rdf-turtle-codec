//! Punctuation and the multi-byte delimiters that start with it.

use super::{Rest, Scan};
use crate::{ReadError, read::lexeme::Kind};

impl Rest<'_> {
    #[inline]
    pub(super) fn symbol(&self, byte: u8) -> Scan {
        match byte {
            b'^' => self.pair(b'^', Kind::Datatype, "datatype marker"),
            b'>' => self.pair(b'>', Kind::ReifiedClose, "reified triple closing delimiter"),
            b'|' => self.pair(b'}', Kind::AnnotationClose, "annotation closing delimiter"),
            b'{' => match self.byte(1) {
                Ok(Some(b'|')) => self.bare(Kind::AnnotationOpen, 2),
                Ok(_) => self.bare(Kind::Symbol(b'{'), 1),
                Err(_) => self.open_symbol(b'{'),
            },
            b')' => match (self.byte(1), self.byte(2)) {
                (Ok(Some(b'>')), Ok(Some(b'>'))) => self.bare(Kind::TripleClose, 3),
                (Err(_), _) | (Ok(Some(b'>')), Err(_)) => self.open_symbol(b')'),
                _ => self.bare(Kind::Symbol(b')'), 1),
            },
            byte => self.bare(Kind::Symbol(byte), 1),
        }
    }

    /// `first` and `second`, or a failure naming `expected`.
    #[inline]
    fn pair(&self, second: u8, kind: Kind, expected: &'static str) -> Scan {
        match self.byte(1) {
            Err(more) => more,
            Ok(Some(byte)) if byte == second => self.bare(kind, 2),
            Ok(_) => Scan::fail(ReadError::Syntax(expected)),
        }
    }

    /// Punctuation that the next bytes, not yet read, could extend.
    #[inline]
    fn open_symbol(&self, byte: u8) -> Scan {
        match self.bare(Kind::Symbol(byte), 1) {
            Scan::Token(lexeme, next) => Scan::Token(lexeme.opened(true), next),
            other => other,
        }
    }
}
