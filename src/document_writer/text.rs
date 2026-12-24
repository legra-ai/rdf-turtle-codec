//! [`Text`] — the output buffer, which knows where in a line it stands.

/// Text with a position.
#[derive(Debug)]
pub(super) struct Text {
    text: String,
    column: usize,
    /// The indentation of the current line.
    indent: usize,
}

impl Text {
    pub(super) const fn new() -> Self {
        Self {
            text: String::new(),
            column: 0,
            indent: 0,
        }
    }

    /// The width of `text`: its Unicode code points.
    pub(super) fn columns(text: &str) -> usize {
        text.chars().count()
    }

    pub(super) fn push(&mut self, text: &str) {
        self.text.push_str(text);
        match text.rfind('\n') {
            Some(end) => self.column = Self::columns(&text[end + 1..]),
            None => self.column += Self::columns(text),
        }
    }

    /// Start a new line with `indent` spaces.
    pub(super) fn line(&mut self, indent: usize) {
        self.end_line();
        self.text.extend(std::iter::repeat_n(' ', indent));
        self.column = indent;
        self.indent = indent;
    }

    pub(super) fn end_line(&mut self) {
        self.text.push('\n');
        self.column = 0;
        self.indent = 0;
    }

    pub(super) const fn column(&self) -> usize {
        self.column
    }

    pub(super) const fn indent(&self) -> usize {
        self.indent
    }

    pub(super) const fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}
