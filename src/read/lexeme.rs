//! Tokens as positions in the reader's input window.

use std::ops::Range;

use rdf_winnow::NumericKind;

/// What a [`Lexeme`] is. The scanner decides it from the bytes alone,
/// without the parser's position, so tokens can be scanned ahead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `<...>`: the body, escapes still encoded.
    Iri,
    /// A short or long string: the body, escapes still encoded.
    String,
    /// `prefix:local`; the mark is the colon's offset.
    Name,
    /// `_:label`: the label.
    Blank,
    /// A bare word: `a`, `true`, `GRAPH`, `PREFIX` and the like.
    Word,
    /// `@` and what follows: a directive or a language tag.
    At,
    /// A numeric shorthand literal, validated while it was scanned.
    Number(NumericKind),
    /// One of `. , ; ( ) [ ] { } ~`.
    Symbol(u8),
    /// `[ ]`, assembled from its two brackets by the parser's cursor.
    AnonymousBlank,
    Datatype,
    TripleOpen,
    TripleClose,
    ReifiedOpen,
    ReifiedClose,
    AnnotationOpen,
    AnnotationClose,
    End,
    /// A scanning error, which the window holds until the parser reaches it.
    Fail,
}

/// One token: its kind and where its text lies in the window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lexeme {
    pub(crate) kind: Kind,
    /// The text contains a backslash escape.
    pub(crate) escaped: bool,
    /// The token ends where the buffered input ends and more input could
    /// still change it: `.` (a decimal), `)` (`)>>`) or `{` (`{|`).
    pub(crate) open: bool,
    start: u32,
    end: u32,
    mark: u32,
}

impl Lexeme {
    #[inline(always)]
    pub(crate) fn new(kind: Kind, text: Range<usize>) -> Self {
        Self {
            kind,
            escaped: false,
            open: false,
            start: Self::position(text.start),
            end: Self::position(text.end),
            mark: 0,
        }
    }

    /// A token without text, at `at`.
    #[inline(always)]
    pub(crate) fn bare(kind: Kind, at: usize) -> Self {
        Self::new(kind, at..at)
    }

    #[inline(always)]
    pub(crate) fn escaped(mut self, escaped: bool) -> Self {
        self.escaped = escaped;
        self
    }

    #[inline(always)]
    pub(crate) fn opened(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Record an offset into the text, such as a prefixed name's colon.
    #[inline(always)]
    pub(crate) fn marked(mut self, mark: usize) -> Self {
        self.mark = Self::position(mark);
        self
    }

    #[inline(always)]
    fn position(at: usize) -> u32 {
        u32::try_from(at).expect("the input window is bounded")
    }

    #[inline]
    pub(crate) fn text(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    #[inline]
    pub(crate) fn mark(&self) -> usize {
        self.mark as usize
    }

    #[inline]
    pub(crate) fn start(&self) -> usize {
        self.start as usize
    }

    /// Move the token by `delta` bytes towards the window's start.
    pub(crate) fn shift(&mut self, delta: usize) {
        let delta = Self::position(delta);
        self.start -= delta;
        self.end -= delta;
    }

    /// Place the token's text at `at`, keeping its length.
    pub(crate) fn relocate(&mut self, at: usize) {
        let length = self.end - self.start;
        self.start = Self::position(at);
        self.end = self.start + length;
    }

    /// Whether the token is a term or the last part of one, and no bracket.
    pub(crate) fn is_term(&self) -> bool {
        matches!(
            self.kind,
            Kind::Iri
                | Kind::String
                | Kind::Name
                | Kind::Blank
                | Kind::Word
                | Kind::At
                | Kind::Number(_)
        )
    }

    /// Whether the token follows a whole statement: it ends or continues it,
    /// or closes what the statement is in.
    pub(crate) fn ends_statement(&self) -> bool {
        matches!(
            self.kind,
            Kind::Symbol(b'.' | b',' | b';' | b']' | b'}' | b'~')
                | Kind::AnnotationOpen
                | Kind::AnnotationClose
        )
    }

    #[inline]
    pub(crate) fn is_symbol(&self, symbol: u8) -> bool {
        self.kind == Kind::Symbol(symbol)
    }
}
