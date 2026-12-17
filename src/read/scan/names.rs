//! Prefixed names, blank-node labels, bare words and `@` words, validated
//! by the name grammars while they are scanned.

use iri_namespace::{ExpansionError, LocalGrammar, NameProduction, NameScan};

use super::{Rest, Scan};
use crate::{ReadError, read::lexeme::Kind};

impl Rest<'_> {
    /// `_:label`, the label a SPARQL 1.0 local name.
    pub(super) fn blank(&self) -> Scan {
        let scan = NameProduction::PnLocalSparql10.scan(&self.bytes[2..]);
        if scan.is_open() && !self.eof && 2 + scan.stop() == self.bytes.len() {
            return self.more_or_too_long();
        }
        if scan.is_empty() {
            return Scan::Fail(ReadError::Syntax("nonempty name"));
        }
        self.named(Kind::Blank, 2, 2 + scan.length(), false)
    }

    /// `prefix:local`, `prefix:` or a bare word.
    pub(super) fn name(&self) -> Scan {
        let prefix = NameProduction::PnPrefix.scan(self.bytes);
        if self.open_at(prefix, 0) {
            return self.more_or_too_long();
        }
        match self.bytes.get(prefix.length()) {
            Some(b':') => {
                let from = prefix.length() + 1;
                let local = NameProduction::PnLocal.scan(&self.bytes[from..]);
                if self.open_at(local, from) {
                    return self.more_or_too_long();
                }
                let end = from + local.length();
                if self
                    .bytes
                    .get(end)
                    .is_some_and(|&byte| Self::continues_name(byte))
                {
                    return self.malformed_local(from);
                }
                let escaped = memchr::memchr(b'\\', &self.bytes[from..end]).is_some();
                match self.named(Kind::Name, 0, end, escaped) {
                    Scan::Token(lexeme, next) => Scan::Token(lexeme.marked(prefix.length()), next),
                    other => other,
                }
            }
            _ if prefix.is_empty() => Scan::Fail(ReadError::Syntax("RDF term or punctuation")),
            _ => self.named(Kind::Word, 0, prefix.length(), false),
        }
    }

    /// The failure for a local name from `from` that its grammar stops
    /// short of: the run of bytes up to a token boundary, as the name
    /// grammar reports it.
    fn malformed_local(&self, from: usize) -> Scan {
        let mut end = from;
        while let Some(&byte) = self.bytes.get(end) {
            if byte == b'\\' {
                end += 2;
            } else if Self::continues_name(byte) || byte == b'.' {
                end += 1;
            } else {
                break;
            }
        }
        if end >= self.bytes.len() && !self.eof {
            return self.more_or_too_long();
        }
        let local = &self.bytes[from..end.min(self.bytes.len())];
        let local = local.strip_suffix(b".").unwrap_or(local);
        let error = std::str::from_utf8(local)
            .ok()
            .and_then(|local| LocalGrammar::PnLocal.validate(local).err());
        Scan::Fail(match error {
            Some(error) => ReadError::Name(ExpansionError::InvalidLocalName(error)),
            None => ReadError::Syntax("RDF name"),
        })
    }

    /// Whether a scan from `from` stopped at the window's end, where more
    /// input could extend the name.
    fn open_at(&self, scan: NameScan, from: usize) -> bool {
        scan.is_open() && !self.eof && from + scan.stop() == self.bytes.len()
    }

    /// A name ending at `end`, which must be followed by a token boundary.
    fn named(&self, kind: Kind, start: usize, end: usize, escaped: bool) -> Scan {
        if end - start > self.limit {
            return self.too_long();
        }
        if self
            .bytes
            .get(end)
            .is_some_and(|&byte| Self::continues_name(byte))
        {
            return Scan::Fail(ReadError::Syntax("RDF name"));
        }
        match self.token(kind, start..end, end) {
            Scan::Token(lexeme, next) => Scan::Token(lexeme.escaped(escaped), next),
            other => other,
        }
    }

    /// A byte that neither ends a name nor may follow one.
    fn continues_name(byte: u8) -> bool {
        !matches!(
            byte,
            b' ' | b'\t'
                | b'\n'
                | b'\r'
                | b'#'
                | b'{'
                | b'}'
                | b','
                | b';'
                | b'<'
                | b'>'
                | b'^'
                | b'"'
                | b'\''
                | b'('
                | b')'
                | b'['
                | b']'
                | b'|'
                | b'~'
                | b'.'
        )
    }

    fn more_or_too_long(&self) -> Scan {
        if self.bytes.len() > self.limit + 2 {
            return self.too_long();
        }
        Scan::More
    }

    /// `@` and letters, then `-` subtags, and `--` and letters for a base
    /// direction: a directive or a language tag. It stops at the grammar
    /// boundary, so `@prefix:` and `"x"@en:item` keep the adjacent name.
    pub(super) fn at_word(&self) -> Scan {
        let run = |from: usize, accepts: fn(&u8) -> bool| {
            from + self.bytes[from..]
                .iter()
                .take_while(|byte| accepts(byte))
                .count()
        };
        let mut end = run(1, u8::is_ascii_alphabetic);
        loop {
            match self.byte(end) {
                Err(more) => return more,
                Ok(Some(b'-')) => {}
                Ok(_) => break,
            }
            end += 1;
            match self.byte(end) {
                Err(more) => return more,
                Ok(Some(b'-')) => {
                    end = run(end + 1, u8::is_ascii_alphabetic);
                    if let Err(more) = self.byte(end) {
                        return more;
                    }
                    break;
                }
                Ok(_) => end = run(end, u8::is_ascii_alphanumeric),
            }
        }
        if end > self.limit {
            return self.too_long();
        }
        self.token(Kind::At, 0..end, end)
    }
}
