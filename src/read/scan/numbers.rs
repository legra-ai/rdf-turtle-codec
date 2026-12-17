//! Numeric shorthand and the `.` that may begin one.

use rdf_winnow::NumericKind;

use super::{Rest, Scan};
use crate::{ReadError, read::lexeme::Kind};

impl Rest<'_> {
    /// `.` followed by a digit begins a decimal; otherwise it is
    /// punctuation, open while the next byte is unknown.
    pub(super) fn dot(&self) -> Scan {
        match self.byte(1) {
            Ok(Some(b'0'..=b'9')) => self.number(),
            Ok(_) => self.bare(Kind::Symbol(b'.'), 1),
            Err(_) => match self.bare(Kind::Symbol(b'.'), 1) {
                Scan::Token(lexeme, next) => Scan::Token(lexeme.opened(true), next),
                other => other,
            },
        }
    }

    /// `[+-]? digits ('.' digits)? exponent?`, or `digits '.' exponent`.
    /// A `.` that no digit or exponent follows ends the statement instead,
    /// and an `e` that no digit follows begins the next name.
    pub(super) fn number(&self) -> Scan {
        let signed = usize::from(matches!(self.bytes[0], b'+' | b'-'));
        let mut end = match self.digits(signed) {
            Ok(end) => end,
            Err(more) => return more,
        };
        let mut digits = end > signed;
        let mut kind = NumericKind::Integer;
        let mut dot = None;
        match self.byte(end) {
            Err(more) => return more,
            Ok(Some(b'.')) => match self.byte(end + 1) {
                Err(more) => return more,
                Ok(Some(b'0'..=b'9')) => {
                    end = match self.digits(end + 1) {
                        Ok(end) => end,
                        Err(more) => return more,
                    };
                    digits = true;
                    kind = NumericKind::Decimal;
                }
                Ok(_) => dot = Some(end),
            },
            Ok(_) => {}
        }
        if digits {
            match self.exponent(dot.map_or(end, |dot| dot + 1)) {
                Err(more) => return more,
                Ok(Some(after)) => {
                    end = after;
                    kind = NumericKind::Double;
                }
                // `1..`: the statement period cannot follow a period.
                Ok(None) if dot.is_some() && self.bytes.get(end + 1) == Some(&b'.') => {
                    return Scan::fail(ReadError::Syntax("duplicate statement period"));
                }
                Ok(None) => {}
            }
        }
        if end > self.limit {
            return self.too_long();
        }
        if !digits {
            return Scan::fail(ReadError::Syntax("numeric or Boolean object"));
        }
        self.token(Kind::Number(kind), 0..end, end)
    }

    /// The end of the digit run from `from`.
    fn digits(&self, from: usize) -> Result<usize, Scan> {
        let run = self.bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let end = from + run;
        if end > self.limit {
            return Err(self.too_long());
        }
        self.byte(end)?;
        Ok(end)
    }

    /// `[eE] [+-]? digits` at `at`: its end, or `None` when no digit
    /// follows the marker.
    fn exponent(&self, at: usize) -> Result<Option<usize>, Scan> {
        if !matches!(self.byte(at)?, Some(b'e' | b'E')) {
            return Ok(None);
        }
        let signed = usize::from(matches!(self.byte(at + 1)?, Some(b'+' | b'-')));
        let first = at + 1 + signed;
        if !matches!(self.byte(first)?, Some(b'0'..=b'9')) {
            return Ok(None);
        }
        self.digits(first).map(Some)
    }
}
