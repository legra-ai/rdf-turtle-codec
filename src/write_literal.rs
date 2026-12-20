//! Number and Boolean shorthand: which literals a bare token stands for.

use crate::text_eq::TextEq;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

/// How the writer spells `xsd:integer`, `xsd:decimal`, `xsd:double` and
/// `xsd:boolean` literals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiteralStyle {
    /// As a bare token (`1`, `-0.50`, `1e0`, `true`) when the lexical form is
    /// exactly the Turtle token of its datatype, and quoted otherwise (`1.`,
    /// `INF`, `TRUE`). Reading the token gives back the identical literal,
    /// with its spelling: `01` and `+1` stay as they are.
    #[default]
    Shorthand,
    /// Always quoted with the datatype: `"1"^^xsd:integer`.
    Quoted,
}

/// The datatypes that have a bare token in Turtle.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenType {
    Integer,
    Decimal,
    Double,
    Boolean,
}

impl TokenType {
    #[inline]
    fn of(datatype: &str) -> Option<Self> {
        // The lengths turn most datatypes away before any text is compared.
        let candidates: &[(&str, Self)] = match datatype.len().checked_sub(XSD.len())? {
            6 => &[("double", Self::Double)],
            7 => &[
                ("integer", Self::Integer),
                ("decimal", Self::Decimal),
                ("boolean", Self::Boolean),
            ],
            _ => return None,
        };
        let name = datatype.as_bytes().get(XSD.len()..)?;
        let &(_, found) = candidates
            .iter()
            .find(|(candidate, _)| candidate.as_bytes() == name)?;
        datatype.text_starts_with(XSD).then_some(found)
    }

    /// Whether `lexical` is this datatype's token in the Turtle grammar:
    ///
    /// ```text
    /// INTEGER  [+-]? [0-9]+
    /// DECIMAL  [+-]? [0-9]* '.' [0-9]+
    /// DOUBLE   [+-]? ([0-9]+ '.' [0-9]* EXPONENT | '.' [0-9]+ EXPONENT | [0-9]+ EXPONENT)
    /// EXPONENT [eE] [+-]? [0-9]+
    /// ```
    fn accepts(self, lexical: &str) -> bool {
        if self == Self::Boolean {
            return matches!(lexical, "true" | "false");
        }
        let unsigned = Self::unsigned(lexical.as_bytes());
        let (whole, rest) = Self::digits(unsigned);
        let (fraction, rest) = match rest {
            [b'.', rest @ ..] => {
                let (digits, rest) = Self::digits(rest);
                (Some(digits), rest)
            }
            _ => (None, rest),
        };
        match self {
            Self::Integer => whole > 0 && fraction.is_none() && rest.is_empty(),
            Self::Decimal => fraction.is_some_and(|digits| digits > 0) && rest.is_empty(),
            Self::Double => whole + fraction.unwrap_or(0) > 0 && Self::is_exponent(rest),
            Self::Boolean => false,
        }
    }

    fn is_exponent(text: &[u8]) -> bool {
        let [b'e' | b'E', rest @ ..] = text else {
            return false;
        };
        let (digits, rest) = Self::digits(Self::unsigned(rest));
        digits > 0 && rest.is_empty()
    }

    fn unsigned(text: &[u8]) -> &[u8] {
        match text {
            [b'+' | b'-', rest @ ..] => rest,
            _ => text,
        }
    }

    /// The number of leading digits and the text after them.
    fn digits(text: &[u8]) -> (usize, &[u8]) {
        let count = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
        (count, &text[count..])
    }
}

impl LiteralStyle {
    /// Whether a typed literal is written as its bare lexical form.
    #[inline]
    pub(crate) fn is_bare(self, lexical: &str, datatype: &str) -> bool {
        self == Self::Shorthand
            && TokenType::of(datatype).is_some_and(|token| token.accepts(lexical))
    }
}
