//! Prefixed names, blank-node labels, bare words and `@` words, validated
//! by the name grammars while they are scanned.

use iri_namespace::{ExpansionError, LocalGrammar, NameProduction, NameScan};

use super::{Rest, Scan, classes::NameByte};
use crate::{ReadError, read::lexeme::Kind};

impl Rest<'_> {
    /// `_:label`, the label a SPARQL 1.0 local name. A label holds no colon,
    /// so in `_:s:p` the name `:p` follows it.
    pub(super) fn blank(&self) -> Scan {
        let scan = NameProduction::PnLocalSparql10.scan(&self.bytes[2..]);
        if self.open(scan) {
            return self.more_or_too_long();
        }
        if scan.is_empty() {
            return Scan::fail(ReadError::Syntax("nonempty name"));
        }
        let end = 2 + scan.length();
        if self.bytes.get(end) == Some(&b':') && end - 2 <= self.limit {
            return self.token(Kind::Blank, 2..end, end);
        }
        self.named(Kind::Blank, 2, end, false)
    }

    /// `prefix:local`, `prefix:` or a bare word.
    #[inline]
    pub(super) fn name(&self) -> Scan {
        match self.ascii_name() {
            Some(scan) => scan,
            None => self.grammar_name(),
        }
    }

    /// The common name: ASCII letters, digits, `_`, `-`, `.` and `:`,
    /// ending before a byte that may follow a name. `None` leaves every
    /// other case, and a name the window may cut, to the name grammar,
    /// which reads these names the same way.
    #[inline(always)]
    pub(super) fn ascii_name(&self) -> Option<Scan> {
        let bytes = self.bytes;
        let mut at = 0;
        match NameByte::of(*bytes.first()?) {
            NameByte::Letter => at = Self::run(bytes, 1, false)?,
            NameByte::Colon => {}
            _ => return None,
        }
        let prefix = Self::trim_dots(bytes, at);
        let stop = NameByte::of(bytes[at]);
        if stop != NameByte::Colon {
            // A bare word.
            return (stop == NameByte::End && prefix > 0)
                .then(|| self.named(Kind::Word, 0, prefix, false));
        }
        if prefix != at {
            return None;
        }
        let from = at + 1;
        let end = match NameByte::of(*bytes.get(from)?) {
            NameByte::Letter | NameByte::Inner if bytes[from] != b'-' => {
                let stop = Self::run(bytes, from + 1, true)?;
                if NameByte::of(bytes[stop]) != NameByte::End {
                    return None;
                }
                Self::trim_dots(bytes, stop)
            }
            NameByte::Colon => {
                let stop = Self::run(bytes, from + 1, true)?;
                if NameByte::of(bytes[stop]) != NameByte::End {
                    return None;
                }
                Self::trim_dots(bytes, stop)
            }
            NameByte::Dot | NameByte::End => from,
            _ => return None,
        };
        Some(match self.named(Kind::Name, 0, end, false) {
            Scan::Token(lexeme, next) => Scan::Token(lexeme.marked(at), next),
            other => other,
        })
    }

    /// The end of a run of name bytes and dots (and colons when `colons`)
    /// from `from`; `None` when the run reaches the window's end.
    #[inline(always)]
    fn run(bytes: &[u8], from: usize, colons: bool) -> Option<usize> {
        let mut at = from;
        loop {
            let class = NameByte::of(*bytes.get(at)?);
            if class.is_name() || class == NameByte::Dot || (colons && class == NameByte::Colon) {
                at += 1;
            } else {
                return Some(at);
            }
        }
    }

    /// `end` moved back over trailing dots, which no name ends with.
    #[inline(always)]
    fn trim_dots(bytes: &[u8], mut end: usize) -> usize {
        while end > 0 && bytes[end - 1] == b'.' {
            end -= 1;
        }
        end
    }

    /// A name read by the full name grammars.
    #[inline(never)]
    pub(super) fn grammar_name(&self) -> Scan {
        let prefix = NameProduction::PnPrefix.scan(self.bytes);
        if self.open(prefix) {
            return self.more_or_too_long();
        }
        match self.bytes.get(prefix.length()) {
            Some(b':') => {
                let from = prefix.length() + 1;
                let local = NameProduction::PnLocal.scan(&self.bytes[from..]);
                if self.open(local) {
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
            _ if prefix.is_empty() => Scan::fail(ReadError::Syntax("RDF term or punctuation")),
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
        Scan::fail(match error {
            Some(error) => ReadError::Name(ExpansionError::InvalidLocalName(error)),
            None => ReadError::Syntax("RDF name"),
        })
    }

    /// Whether the window ended inside the scan, perhaps in the middle of a
    /// character or an escape, where more input could extend the name.
    fn open(&self, scan: NameScan) -> bool {
        scan.is_open() && !self.eof
    }

    /// A name ending at `end`, which must be followed by a token boundary.
    #[inline(always)]
    fn named(&self, kind: Kind, start: usize, end: usize, escaped: bool) -> Scan {
        if end - start > self.limit {
            return self.too_long();
        }
        if self
            .bytes
            .get(end)
            .is_some_and(|&byte| Self::continues_name(byte))
        {
            return Scan::fail(ReadError::Syntax("RDF name"));
        }
        match self.token(kind, start..end, end) {
            Scan::Token(lexeme, next) => Scan::Token(lexeme.escaped(escaped), next),
            other => other,
        }
    }

    /// A byte that neither ends a name nor may follow one.
    #[inline(always)]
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
        if self.bytes.len() > self.limit.saturating_add(2) {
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
