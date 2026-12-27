//! [`QuotedString`] — a literal between quotation marks.

use memchr::memchr2;
use rdf_canonical_form::{InvisibleCharacter, InvisibleCharacters};

/// Writes strings between `"`, or between `"""` if they have a line feed.
pub(super) struct QuotedString<'t> {
    text: &'t str,
    /// It is between `"""`, where a line feed and one or two quotation marks
    /// stand as they are.
    is_long: bool,
    /// The next quotation mark or backslash.
    mark: Option<usize>,
    /// The next character that nobody sees.
    invisible: Option<(usize, InvisibleCharacter)>,
}

impl<'t> QuotedString<'t> {
    pub(super) fn append(out: &mut String, text: &'t str) {
        let string = Self {
            text,
            is_long: text.contains('\n'),
            mark: Self::mark_from(text, 0),
            invisible: InvisibleCharacters::first_in(text),
        };
        let quotes = if string.is_long { "\"\"\"" } else { "\"" };
        out.push_str(quotes);
        string.body(out);
        out.push_str(quotes);
    }

    /// Copies what lies between two characters that need a look at once.
    fn body(mut self, out: &mut String) {
        let mut start = 0;
        // How many quotation marks precede, not escaped.
        let mut run = 0;
        loop {
            let invisible = self.invisible.map(|(at, _)| at);
            let Some(at) = self.mark.into_iter().chain(invisible).min() else {
                break;
            };
            if at > start {
                out.push_str(&self.text[start..at]);
                run = 0;
            }
            if let Some((_, character)) = self.invisible.filter(|(found, _)| *found == at) {
                Self::push_invisible(out, character);
                run = 0;
                start = at + character.get().len_utf8();
                let next = InvisibleCharacters::first_in(&self.text[start..]);
                self.invisible = next.map(|(at, character)| (start + at, character));
                continue;
            }
            start = at + 1;
            if self.text.as_bytes()[at] == b'\\' {
                out.push_str("\\\\");
                run = 0;
            } else if self.is_long && run < 2 && start < self.text.len() {
                out.push('"');
                run += 1;
            } else {
                out.push_str("\\\"");
                run = 0;
            }
            self.mark = Self::mark_from(self.text, start);
        }
        out.push_str(&self.text[start..]);
    }

    fn mark_from(text: &str, start: usize) -> Option<usize> {
        memchr2(b'"', b'\\', &text.as_bytes()[start..]).map(|at| start + at)
    }

    /// The short forms come first. A line feed is only in long strings.
    fn push_invisible(out: &mut String, character: InvisibleCharacter) {
        match character.get() {
            '\n' => out.push('\n'),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{C}' => out.push_str("\\f"),
            _ => out.push_str(&character.to_string()),
        }
    }
}
