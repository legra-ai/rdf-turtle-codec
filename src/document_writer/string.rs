//! [`QuotedString`] — a literal between quotation marks.

use std::fmt::Write as _;

/// Writes strings between `"`, or between `"""` if they have a line feed.
pub(super) struct QuotedString;

impl QuotedString {
    pub(super) fn append(out: &mut String, text: &str) {
        let is_long = text.contains('\n');
        let quotes = if is_long { "\"\"\"" } else { "\"" };
        out.push_str(quotes);
        // How many quotation marks precede, not escaped.
        let mut run = 0;
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            if character == '"' {
                let is_last = characters.peek().is_none();
                if is_long && run < 2 && !is_last {
                    out.push('"');
                    run += 1;
                } else {
                    out.push_str("\\\"");
                    run = 0;
                }
                continue;
            }
            run = 0;
            match character {
                '\n' => out.push('\n'),
                '\\' => out.push_str("\\\\"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\u{8}' => out.push_str("\\b"),
                '\u{C}' => out.push_str("\\f"),
                other if Self::is_invisible(other) => {
                    let _ = write!(out, "\\u{:04X}", u32::from(other));
                }
                other => out.push(other),
            }
        }
        out.push_str(quotes);
    }

    /// Control characters, the line and paragraph separators, which some
    /// editors take for line breaks, and the byte order mark. None of them
    /// survives editing for sure.
    const fn is_invisible(character: char) -> bool {
        matches!(
            character,
            '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}'
        )
    }
}
