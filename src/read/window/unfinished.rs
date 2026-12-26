//! [`Unfinished`]: when a token that arrives in pieces is worth scanning
//! again.

use memchr::{memchr, memchr2, memchr3};

/// The token at the end of the buffered bytes that runs past them.
///
/// The scanner starts at a token's first byte, so scanning after each read
/// would cost the square of the token's length when a source delivers a few
/// bytes at a time. Each byte is instead looked at once for the end of the
/// token, and a token without one is scanned again only when it has doubled.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Unfinished {
    /// The bytes there were when the token was scanned last; zero without
    /// an unfinished token.
    scanned: usize,
    /// Where the search for the end goes on.
    searched: usize,
}

/// Where a token may end.
enum End {
    /// The position after the first byte that may end it.
    At(usize),
    /// Not before this position.
    From(usize),
}

impl Unfinished {
    /// Tokens this short are scanned after every read.
    const SHORT: usize = 64;

    /// Whether there is an unfinished token.
    #[inline]
    pub(super) const fn is_some(self) -> bool {
        self.scanned > 0
    }

    /// The token that has the bytes `token`, was scanned, and goes on.
    pub(super) fn new(token: &[u8]) -> Self {
        // The scan found no end in these bytes. The last two may be a part
        // of one.
        let last = token.len().saturating_sub(2);
        let backslashes = token[..last]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count();
        Self {
            scanned: token.len(),
            searched: last + backslashes % 2,
        }
    }

    /// Whether to scan `token`, the bytes there are of it now: it may be
    /// complete, longer than `limit`, or an error in it is due.
    pub(super) fn is_due(&mut self, token: &[u8], limit: usize) -> bool {
        if token.len() <= Self::SHORT || token.len() / 2 >= self.scanned || token.len() > limit {
            return true;
        }
        match End::search(token, self.searched) {
            End::At(after) => {
                self.searched = after;
                true
            }
            End::From(next) => {
                self.searched = next;
                false
            }
        }
    }
}

impl End {
    /// Search `token`, which has more than three bytes, on from `from`.
    fn search(token: &[u8], from: usize) -> Self {
        let from = from.max(1);
        match token[0] {
            quote @ (b'"' | b'\'') if token[1] == quote && token[2] == quote => {
                Self::long(token, from.max(3), quote)
            }
            quote @ (b'"' | b'\'') => {
                Self::escaped(token, from, |rest| memchr3(quote, b'\\', b'\n', rest))
            }
            b'<' => match memchr(b'>', &token[from..]) {
                Some(found) => Self::At(from + found + 1),
                None => Self::From(token.len()),
            },
            b'@' => Self::first(token, from, |byte| {
                !byte.is_ascii_alphanumeric() && byte != b'-'
            }),
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                Self::first(token, from, |byte| !byte.is_ascii_digit())
            }
            // A blank node label ends at a colon, which `_:` has as well.
            b'_' => Self::name(token, from.max(2), |byte| {
                byte == b':' || Self::follows_name(byte)
            }),
            _ => Self::name(token, from, Self::follows_name),
        }
    }

    /// The first byte that `ends` the token.
    fn first(token: &[u8], from: usize, ends: impl Fn(u8) -> bool) -> Self {
        match token[from..].iter().position(|&byte| ends(byte)) {
            Some(found) => Self::At(from + found + 1),
            None => Self::From(token.len()),
        }
    }

    fn name(token: &[u8], from: usize, ends: impl Fn(u8) -> bool) -> Self {
        Self::escaped(token, from, |rest| {
            rest.iter().position(|&byte| byte == b'\\' || ends(byte))
        })
    }

    /// The first byte that `find` finds and that no backslash escapes;
    /// `find` finds backslashes too.
    fn escaped(token: &[u8], mut at: usize, find: impl Fn(&[u8]) -> Option<usize>) -> Self {
        while let Some(found) = token.get(at..).and_then(&find) {
            at += found;
            if token[at] != b'\\' {
                return Self::At(at + 1);
            }
            at += 2;
        }
        Self::From(at.max(token.len()))
    }

    /// The first three `quote`s in a row that no backslash escapes.
    fn long(token: &[u8], mut at: usize, quote: u8) -> Self {
        while let Some(found) = token.get(at..).and_then(|rest| memchr2(quote, b'\\', rest)) {
            at += found;
            if token[at] == b'\\' {
                at += 2;
                continue;
            }
            let run = token[at..]
                .iter()
                .take(3)
                .take_while(|&&byte| byte == quote)
                .count();
            if run == 3 {
                return Self::At(at + 3);
            }
            if at + run == token.len() {
                return Self::From(at);
            }
            at += run;
        }
        Self::From(at.max(token.len()))
    }

    /// Whether `byte` ends any name.
    const fn follows_name(byte: u8) -> bool {
        matches!(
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
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Unfinished;

    /// How often `token` is scanned when it arrives byte by byte, and
    /// whether it is at its last byte.
    fn scans(token: &str) -> (usize, bool) {
        let mut unfinished = Unfinished::default();
        let mut count = 0;
        let mut last = false;
        for length in 1..=token.len() {
            let token = &token.as_bytes()[..length];
            last = unfinished.is_due(token, usize::MAX);
            if last {
                count += 1;
                unfinished = Unfinished::new(token);
            }
        }
        (count, last)
    }

    #[test]
    fn a_token_is_scanned_a_logarithmic_number_of_times_and_at_its_end() {
        let long = "a".repeat(100_000);
        for token in [
            format!("\"{long}\""),
            format!("'{}'", "\\'\\\\\"".repeat(20_000)),
            format!("\"{long}\n"),
            format!("\"\"\"{}\"\"\"", "a\"\"\\\"\n".repeat(20_000)),
            format!("<urn:{long}>"),
            format!("<urn:{}>", "\\u00e9".repeat(20_000)),
            format!("e:{long} "),
            format!("e:{}<", "\\-.b".repeat(20_000)),
            format!("{long}~"),
            format!("_:{long}:"),
            format!("@en{};", "-abcdefg".repeat(10_000)),
            format!("1{}.", "0".repeat(100_000)),
            format!("1.{}E", "0".repeat(100_000)),
        ] {
            let (count, last) = scans(&token);
            assert!(last, "the end of {} is missed", &token[..5]);
            assert!(count < Unfinished::SHORT + 16, "{count} scans");
        }
    }
}
