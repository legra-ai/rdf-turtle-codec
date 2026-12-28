//! IRI references and strings: tokens closed by a delimiter.

use memchr::memchr2;

use super::{Rest, Scan};
use crate::{ReadError, read::lexeme::Kind};

impl Rest<'_> {
    /// `<<(`, `<<` or an IRI reference.
    pub(super) fn angle(&self) -> Scan {
        match self.byte(1) {
            Err(more) => more,
            Ok(Some(b'<')) => match self.byte(2) {
                Err(more) => more,
                Ok(Some(b'(')) => self.bare(Kind::TripleOpen, 3),
                Ok(_) => self.bare(Kind::ReifiedOpen, 2),
            },
            Ok(_) => self.iri(),
        }
    }

    /// `<`, the body up to the first `>`, and `>`. The body is validated as
    /// an IRI when the parser decodes it; RFC 3987 admits none of the bytes
    /// an IRI reference may not hold unescaped.
    fn iri(&self) -> Scan {
        // One pass finds the closing `>` and notes escapes and non-ASCII
        // bytes: IRI bodies are short, where three library scans cost more
        // than the bytes they look at.
        let mut end = 1;
        let mut escaped = false;
        let mut wide = false;
        loop {
            let Some(&byte) = self.bytes.get(end) else {
                return self.unclosed(1);
            };
            if byte == b'>' {
                break;
            }
            escaped |= byte == b'\\';
            wide |= byte >= 0x80;
            end += 1;
        }
        let body = &self.bytes[1..end];
        if body.len() > self.limit {
            return self.too_long();
        }
        if wide && std::str::from_utf8(body).is_err() {
            return Scan::fail(ReadError::Syntax("UTF-8 token"));
        }
        self.with_escapes(self.token(Kind::Iri, 1..end, end + 1), escaped)
    }

    /// A string in `quote`s: short, long, or empty.
    pub(super) fn quoted(&self, quote: u8) -> Scan {
        match self.byte(1) {
            Err(more) => more,
            Ok(Some(second)) if second == quote => match self.byte(2) {
                Err(more) => more,
                Ok(Some(third)) if third == quote => self.long(quote),
                Ok(_) => self.token(Kind::String, 1..1, 2),
            },
            Ok(_) => self.short(quote),
        }
    }

    /// A one-line string: up to the next unescaped `quote`.
    fn short(&self, quote: u8) -> Scan {
        let mut at = 1;
        let mut escaped = false;
        let end = loop {
            let Some(found) = memchr2(quote, b'\\', &self.bytes[at..]) else {
                break None;
            };
            at += found;
            if self.bytes[at] == quote {
                break Some(at);
            }
            escaped = true;
            at += 2;
            if at > self.bytes.len() {
                break None;
            }
        };
        let scanned = &self.bytes[1..end.unwrap_or(self.bytes.len()).min(self.bytes.len())];
        if memchr2(b'\n', b'\r', scanned).is_some() {
            return Scan::fail(ReadError::Syntax("character within IRI or short string"));
        }
        let Some(end) = end else {
            return self.unclosed(1);
        };
        self.body(1..end, end + 1, escaped, false)
    }

    /// A multi-line string: up to the first unescaped run of three
    /// `quote`s.
    fn long(&self, quote: u8) -> Scan {
        let mut at = 3;
        let mut escaped = false;
        loop {
            let Some(found) = memchr2(quote, b'\\', self.bytes.get(at..).unwrap_or_default())
            else {
                return self.unclosed(3);
            };
            at += found;
            if self.bytes[at] == b'\\' {
                escaped = true;
                at += 2;
                continue;
            }
            let run = self.bytes[at..]
                .iter()
                .take(3)
                .take_while(|&&byte| byte == quote)
                .count();
            if run == 3 {
                return self.body(3..at, at + 3, escaped, true);
            }
            if at + run == self.bytes.len() {
                return self.unclosed(3);
            }
            at += run;
        }
    }

    /// A delimited body after its delimiters were found. A long string is
    /// marked 1.
    fn body(
        &self,
        body: std::ops::Range<usize>,
        consumed: usize,
        escaped: bool,
        long: bool,
    ) -> Scan {
        if body.len() > self.limit {
            return self.too_long();
        }
        if !Self::utf8(&self.bytes[body.clone()]) {
            return Scan::fail(ReadError::Syntax("UTF-8 token"));
        }
        match self.token(Kind::String, body, consumed) {
            Scan::Token(lexeme, next) => {
                Scan::Token(lexeme.escaped(escaped).marked(usize::from(long)), next)
            }
            other => other,
        }
    }

    fn with_escapes(&self, scan: Scan, escaped: bool) -> Scan {
        match scan {
            Scan::Token(lexeme, next) => Scan::Token(lexeme.escaped(escaped), next),
            other => other,
        }
    }

    /// No closing delimiter in the window: more input, unless the body
    /// already exceeds the limit or the input has ended.
    fn unclosed(&self, opening: usize) -> Scan {
        if self.bytes.len() > self.limit.saturating_add(2 * opening) {
            return self.too_long();
        }
        if self.eof {
            return Scan::fail(ReadError::Syntax("closing token delimiter"));
        }
        Scan::More
    }
}
