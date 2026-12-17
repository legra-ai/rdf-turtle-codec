//! Byte classes of delimited tokens and names, and escape decoding.

use crate::{ReadError, read_store::TextPool};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delimited {
    Iri,
    Short,
    Long,
}

impl Delimited {
    /// Whether `byte` is ordinary payload inside this token: neither the
    /// closing delimiter, an escape, nor a byte the token forbids.
    pub(crate) fn is_plain(self, byte: u8, end: u8) -> bool {
        byte != end
            && byte != b'\\'
            && match self {
                Self::Long => true,
                Self::Short => !matches!(byte, b'\n' | b'\r'),
                Self::Iri => {
                    byte > b' ' && !matches!(byte, b'<' | b'"' | b'{' | b'}' | b'|' | b'^' | b'`')
                }
            }
    }
}

/// A prefixed-name or keyword byte copied verbatim: not a token boundary,
/// an escape, or a dot (whose meaning depends on what follows).
pub(crate) fn is_plain_name_byte(byte: u8) -> bool {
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
            | b'\\'
            | b'.'
    )
}

/// The token text with its escapes removed. Text without escapes keeps
/// the scanned buffer instead of copying it.
pub(crate) fn decode(
    scanned: Vec<u8>,
    literal: bool,
    pool: &mut TextPool,
) -> Result<String, ReadError> {
    if memchr::memchr(b'\\', &scanned).is_none() {
        return String::from_utf8(scanned).map_err(|_| ReadError::Syntax("UTF-8 token"));
    }
    let value = decode_into(&scanned, literal, pool.take());
    pool.give_bytes(scanned);
    value
}

/// Decode `bytes` into `value`, which is cleared first.
pub(crate) fn decode_into(
    mut bytes: &[u8],
    literal: bool,
    mut value: String,
) -> Result<String, ReadError> {
    value.clear();
    if memchr::memchr(b'\\', bytes).is_none() {
        value.push_str(utf8(bytes)?);
        return Ok(value);
    }
    while let Some(i) = bytes.iter().position(|&byte| byte == b'\\') {
        value.push_str(utf8(&bytes[..i])?);
        let escape = *bytes
            .get(i + 1)
            .ok_or(ReadError::Syntax("escaped character"))?;
        bytes = &bytes[i + 2..];
        match escape {
            b'u' | b'U' => {
                let width = if escape == b'u' { 4 } else { 8 };
                let digits = bytes
                    .get(..width)
                    .ok_or(ReadError::Syntax("Unicode escape"))?;
                if !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(ReadError::Syntax("Unicode escape"));
                }
                let code = u32::from_str_radix(utf8(digits)?, 16)
                    .map_err(|_| ReadError::Syntax("Unicode escape"))?;
                value.push(char::from_u32(code).ok_or(ReadError::Syntax("Unicode scalar"))?);
                bytes = &bytes[width..];
            }
            escape if literal => value.push(match escape {
                b't' => '\t',
                b'b' => '\u{8}',
                b'n' => '\n',
                b'r' => '\r',
                b'f' => '\u{c}',
                b'"' => '"',
                b'\'' => '\'',
                b'\\' => '\\',
                _ => return Err(ReadError::Syntax("string escape")),
            }),
            _ => return Err(ReadError::Syntax("IRI Unicode escape")),
        }
    }
    value.push_str(utf8(bytes)?);
    Ok(value)
}

fn utf8(bytes: &[u8]) -> Result<&str, ReadError> {
    if bytes.is_ascii() {
        // SAFETY: ASCII is UTF-8.
        return Ok(unsafe { std::str::from_utf8_unchecked(bytes) });
    }
    std::str::from_utf8(bytes).map_err(|_| ReadError::Syntax("UTF-8 token"))
}
