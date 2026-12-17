//! Decoding the backslash escapes of strings and IRI references.

use crate::ReadError;

/// Which escapes a token admits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Escapes {
    /// `ECHAR` and `UCHAR`, in strings.
    String,
    /// `UCHAR` only, in IRI references.
    Iri,
}

impl Escapes {
    /// Append `text` to `value` with its escapes decoded.
    pub(crate) fn decode_into(self, text: &str, value: &mut String) -> Result<(), ReadError> {
        let mut rest = text;
        while let Some(at) = memchr::memchr(b'\\', rest.as_bytes()) {
            value.push_str(&rest[..at]);
            let escape = *rest
                .as_bytes()
                .get(at + 1)
                .filter(|byte| byte.is_ascii())
                .ok_or(ReadError::Syntax("escaped character"))?;
            rest = &rest[at + 2..];
            match escape {
                b'u' | b'U' => {
                    let width = if escape == b'u' { 4 } else { 8 };
                    let digits = rest
                        .get(..width)
                        .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                        .ok_or(ReadError::Syntax("Unicode escape"))?;
                    let code = u32::from_str_radix(digits, 16)
                        .map_err(|_| ReadError::Syntax("Unicode escape"))?;
                    value.push(char::from_u32(code).ok_or(ReadError::Syntax("Unicode scalar"))?);
                    rest = &rest[width..];
                }
                escape if self == Self::String => value.push(Self::character(escape)?),
                _ => return Err(ReadError::Syntax("IRI Unicode escape")),
            }
        }
        value.push_str(rest);
        Ok(())
    }

    /// The character an `ECHAR` stands for.
    fn character(escape: u8) -> Result<char, ReadError> {
        Ok(match escape {
            b't' => '\t',
            b'b' => '\u{8}',
            b'n' => '\n',
            b'r' => '\r',
            b'f' => '\u{c}',
            b'"' => '"',
            b'\'' => '\'',
            b'\\' => '\\',
            _ => return Err(ReadError::Syntax("string escape")),
        })
    }
}
