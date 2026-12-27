//! [`Text`] — the output buffer, which knows where in a line it stands.

/// Text with a position.
#[derive(Debug)]
pub(super) struct Text {
    text: String,
    column: usize,
    /// The indentation of the current line, without the base.
    indent: usize,
    /// The indentation of everything, which the numbers of others do not have.
    base: usize,
    /// What the line ends with, after everything else.
    end: String,
}

impl Text {
    pub(super) const fn new() -> Self {
        Self {
            text: String::new(),
            column: 0,
            indent: 0,
            base: 0,
            end: String::new(),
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

    /// Indent the lines from here on by `base` spaces more.
    pub(super) const fn set_base(&mut self, base: usize) {
        self.base = base;
    }

    pub(super) const fn base(&self) -> usize {
        self.base
    }

    /// Start the text of a line that is empty so far.
    pub(super) fn start_line(&mut self) {
        self.text.extend(std::iter::repeat_n(' ', self.base));
        self.column = self.base;
    }

    /// Start a new line with `indent` spaces, not counting the base.
    pub(super) fn line(&mut self, indent: usize) {
        self.end_line();
        self.start_line();
        self.text.extend(std::iter::repeat_n(' ', indent));
        self.column += indent;
        self.indent = indent;
    }

    /// End the line with `comment`, whatever comes before that.
    pub(super) fn end_with(&mut self, comment: &str) {
        self.end = [" ", comment.trim_end_matches('\n')].concat();
    }

    pub(super) fn end_line(&mut self) {
        self.text.push_str(&self.end);
        self.end.clear();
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
