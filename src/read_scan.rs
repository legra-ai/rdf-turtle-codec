//! The lexer's fast path: tokens that lie wholly inside the buffered input.
//!
//! A [`BufferedScan`] looks only at bytes already read and never waits. It
//! recognises the common tokens and copies each one out of the buffer once.
//! Anything it is not sure about (a token running past the buffered bytes,
//! escapes in names, comments, RDF 1.2 delimiters, errors) it leaves to the
//! byte-wise lexer, so both paths produce the same tokens and errors.

use crate::read_lexer::{Delimited, Token, decode, is_plain_name_byte};

/// A token recognised from the buffer and the bytes it spans, including
/// the whitespace before it.
pub(super) struct Scanned {
    pub(super) consumed: usize,
    pub(super) token: Token,
}

/// One synchronous look at the buffered input.
pub(super) struct BufferedScan<'a> {
    bytes: &'a [u8],
    limit: usize,
}

impl<'a> BufferedScan<'a> {
    pub(super) fn new(bytes: &'a [u8], limit: usize) -> Self {
        Self { bytes, limit }
    }

    /// The next token, or `None` when the byte-wise lexer must decide.
    /// `spare` supplies a reusable buffer for names.
    pub(super) fn token(&self, numeric_position: bool, spare: &mut String) -> Option<Scanned> {
        let start = self
            .bytes
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))?;
        let (length, token) = self.token_at(start, numeric_position, spare)?;
        Some(Scanned {
            consumed: start + length,
            token,
        })
    }

    fn token_at(&self, at: usize, numeric: bool, spare: &mut String) -> Option<(usize, Token)> {
        let rest = &self.bytes[at..];
        let byte = rest[0];
        match byte {
            b'<' if rest.get(1)? != &b'<' => self.delimited(rest, Delimited::Iri, b'>'),
            quote @ (b'"' | b'\'') if rest.get(1)? != &quote => {
                self.delimited(rest, Delimited::Short, quote)
            }
            b'@' => self.language(rest),
            b'^' => (rest.get(1)? == &b'^').then_some((2, Token::Datatype)),
            b'.' if numeric => (!rest.get(1)?.is_ascii_digit()).then_some((1, Token::Symbol(b'.'))),
            b'0'..=b'9' | b'+' | b'-' if numeric => self.number(rest),
            b'.' | b'{' | b'}' | b',' | b';' | b'(' | b')' | b']' => Some((1, Token::Symbol(byte))),
            b'[' => Self::bracket(rest),
            b'<' | b'"' | b'\'' | b'>' | b'~' | b'|' | b'#' => None,
            _ => self.word(rest, spare),
        }
    }

    /// An IRI or short string with its closing delimiter in the buffer.
    fn delimited(&self, rest: &[u8], kind: Delimited, end: u8) -> Option<(usize, Token)> {
        let mut at = 1;
        loop {
            let byte = *rest.get(at)?;
            if byte == end {
                break;
            }
            if byte == b'\\' {
                rest.get(at + 1)?;
                at += 2;
            } else if kind.is_plain(byte, end) {
                at += 1;
            } else {
                return None;
            }
        }
        let body = &rest[1..at];
        if body.len() > self.limit {
            return None;
        }
        let text = decode(body.to_vec(), kind != Delimited::Iri).ok()?;
        let token = match kind {
            Delimited::Iri => Token::Iri(text),
            Delimited::Short | Delimited::Long => Token::String(text),
        };
        Some((at + 1, token))
    }

    /// `[` or, when only whitespace separates it from `]`, an anonymous
    /// blank node.
    fn bracket(rest: &[u8]) -> Option<(usize, Token)> {
        let inner = rest[1..]
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))?;
        match rest[1 + inner] {
            b']' => Some((inner + 2, Token::AnonymousBlank)),
            b'#' => None,
            _ => Some((1, Token::Symbol(b'['))),
        }
    }

    /// `@` and letters, ending before a byte other than `-`.
    fn language(&self, rest: &[u8]) -> Option<(usize, Token)> {
        let letters = rest[1..]
            .iter()
            .position(|byte| !byte.is_ascii_alphabetic())?;
        let end = 1 + letters;
        if rest[end] == b'-' || end > self.limit {
            return None;
        }
        Some((end, Token::Word(ascii(&rest[..end]))))
    }

    /// An integer or decimal whose end is in the buffer.
    fn number(&self, rest: &[u8]) -> Option<(usize, Token)> {
        let mut end = usize::from(matches!(rest[0], b'+' | b'-'));
        let digits = |from: usize| {
            rest[from..]
                .iter()
                .position(|byte| !byte.is_ascii_digit())
                .map(|run| from + run)
        };
        end = digits(end)?;
        if end == usize::from(matches!(rest[0], b'+' | b'-')) {
            return None;
        }
        if rest[end] == b'.' {
            if !rest.get(end + 1)?.is_ascii_digit() {
                return None;
            }
            end = digits(end + 1)?;
        }
        if matches!(rest[end], b'.' | b'e' | b'E') || end > self.limit {
            return None;
        }
        Some((end, Token::Word(ascii(&rest[..end]))))
    }

    /// A name without escapes or dots, ending at a token boundary.
    fn word(&self, rest: &[u8], spare: &mut String) -> Option<(usize, Token)> {
        let end = rest.iter().position(|&byte| !is_plain_name_byte(byte))?;
        if matches!(rest[end], b'\\' | b'.') || end > self.limit {
            return None;
        }
        let text = std::str::from_utf8(&rest[..end]).ok()?;
        let mut word = std::mem::take(spare);
        word.clear();
        word.push_str(text);
        Some((end, Token::Word(word)))
    }
}

fn ascii(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("scanned ASCII")
}
