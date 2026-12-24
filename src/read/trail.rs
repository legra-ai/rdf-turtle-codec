//! [`Trail`] — finds what each comment belongs to.

use iri_rfc3987::Iri;
use rdf_canonical_form::{Comment, CommentPlace, DocumentPlace};
use rdf_structural_model::{Subject, Triple};

use super::window::{Capture, ScannedComment};

/// What the parser saw at a token.
pub(super) enum Sight {
    Subject(Subject),
    Property(Subject, Iri<String>),
    /// A value that is one term.
    Value(Triple),
    /// The start of a value with brackets.
    Open(Triple),
    /// The end of a value with brackets or annotations.
    Closed(Triple),
    /// Something with predicates of its own starts, that is not a value
    /// itself or whose term is not known yet.
    Nested {
        is_value: bool,
    },
    /// The end of what is said about a subject.
    End(Subject),
    /// A directive, with the namespace if it declares a prefix.
    Directive(Option<String>),
    Finish,
}

/// The first or last token of something, and what it is.
struct Mark {
    token: u64,
    sight: Sight,
}

/// The property that values are being read of.
#[derive(Clone, Copy, Default)]
struct OpenProperty {
    /// `None` for the members of a collection.
    token: Option<u64>,
    values: usize,
}

/// Follows the parser, and gives every comment a place.
pub(super) struct Trail {
    // bounded: by the tokens scanned ahead.
    marks: Vec<Mark>,
    last: Option<Mark>,
    /// The one before `last`, if that is an end.
    before_end: Option<Mark>,
    property: OpenProperty,
    // bounded: one per open structure, up to the nesting limits.
    outer: Vec<OpenProperty>,
    /// A directive or statement has been seen.
    is_started: bool,
    // bounded: by the limit of `Capture`.
    placed: Vec<(DocumentPlace, Comment)>,
}

impl Trail {
    pub(super) const fn new() -> Self {
        Self {
            marks: Vec::new(),
            last: None,
            before_end: None,
            property: OpenProperty {
                token: None,
                values: 0,
            },
            outer: Vec::new(),
            is_started: false,
            placed: Vec::new(),
        }
    }

    pub(super) fn see(&mut self, token: u64, sight: Sight) {
        self.marks.push(Mark { token, sight });
    }

    /// The step that saw the last marks is undone.
    pub(super) fn undo(&mut self) {
        self.marks.clear();
    }

    pub(super) fn take(&mut self) -> Vec<(DocumentPlace, Comment)> {
        std::mem::take(&mut self.placed)
    }

    /// The steps that saw the marks are done.
    pub(super) fn follow(&mut self, capture: &mut Capture) {
        for mark in std::mem::take(&mut self.marks) {
            // What nests is named by a later mark.
            if !matches!(mark.sight, Sight::Nested { .. }) {
                self.comments_before(&mark, capture);
            }
            self.step(mark);
        }
    }

    fn comments_before(&mut self, mark: &Mark, capture: &mut Capture) {
        let start = self.placed.len();
        while let Some(comment) = capture.next_before(mark.token) {
            let beside = if comment.is_alone {
                None
            } else {
                self.beside(&comment)
            };
            let place = beside.unwrap_or_else(|| mark.sight.above());
            self.placed.push((place, comment.into_comment()));
        }
        if !self.is_started {
            self.is_started = true;
            self.settle_start(start, &mark.sight);
        }
    }

    /// The comments before the first directive are those of the document. So
    /// are those before the first statement, but for the ones directly above
    /// it.
    fn settle_start(&mut self, start: usize, first: &Sight) {
        let first_comments = &mut self.placed[start..];
        let of_document = match first {
            Sight::Directive(_) | Sight::Finish => first_comments.len(),
            _ => first_comments
                .iter()
                .rposition(|(_, comment)| comment.is_detached())
                .map_or(0, |last| last + 1),
        };
        for (place, _) in &mut first_comments[..of_document] {
            *place = DocumentPlace::Start;
        }
    }

    /// The place of a comment at the end of a line; `None` if it belongs to
    /// what comes next, of which the line has the beginning.
    fn beside(&self, comment: &ScannedComment) -> Option<DocumentPlace> {
        let is_on_line = |mark: &&Mark| mark.token >= comment.line;
        let last = self.last.as_ref()?;
        if matches!(last.sight, Sight::End(_) | Sight::Directive(_)) && !is_on_line(&last) {
            return None;
        }
        let mark = match last.sight {
            // The full stop after a statement on the same line.
            Sight::End(_) => self.before_end.as_ref().filter(is_on_line).unwrap_or(last),
            _ => last,
        };
        let place = match &mark.sight {
            Sight::Value(triple) | Sight::Closed(triple) => {
                let has_property = self.property.token.is_some_and(|it| it >= comment.line);
                if has_property && self.property.values > 1 {
                    let (subject, property) = (triple.subject(), triple.predicate());
                    CommentPlace::PropertyLine(subject.clone(), property.clone())
                } else {
                    CommentPlace::ValueLine(triple.clone())
                }
            }
            Sight::Directive(Some(namespace)) => {
                return Some(DocumentPlace::PrefixLine(namespace.clone()));
            }
            other => return Some(other.above()),
        };
        Some(DocumentPlace::Graph(Box::new(place)))
    }

    fn step(&mut self, mark: Mark) {
        match &mark.sight {
            Sight::Property(..) => {
                self.property = OpenProperty {
                    token: Some(mark.token),
                    values: 0,
                };
            }
            Sight::Value(_) => self.property.values += 1,
            Sight::Open(_) => self.enter(true),
            Sight::Nested { is_value } => {
                self.enter(*is_value);
                return;
            }
            Sight::Closed(_) => self.property = self.outer.pop().unwrap_or_default(),
            Sight::Subject(_) | Sight::End(_) | Sight::Directive(_) | Sight::Finish => {}
        }
        let previous = self.last.replace(mark);
        match previous {
            Some(Mark {
                sight: Sight::End(_),
                ..
            }) => {}
            previous => self.before_end = previous,
        }
    }

    fn enter(&mut self, is_value: bool) {
        self.property.values += usize::from(is_value);
        self.outer.push(self.property);
        self.property = OpenProperty::default();
    }
}

impl Sight {
    /// The place of a comment above it.
    fn above(&self) -> DocumentPlace {
        let place = match self {
            Self::Subject(subject) => CommentPlace::Subject(subject.clone()),
            Self::Property(subject, property) => {
                CommentPlace::Property(subject.clone(), property.clone())
            }
            Self::Value(triple) | Self::Open(triple) | Self::Closed(triple) => {
                CommentPlace::Value(triple.clone())
            }
            Self::End(subject) => CommentPlace::End(subject.clone()),
            Self::Directive(Some(namespace)) => {
                return DocumentPlace::Prefix(namespace.clone());
            }
            Self::Directive(None) | Self::Nested { .. } => return DocumentPlace::Start,
            Self::Finish => return DocumentPlace::End,
        };
        DocumentPlace::Graph(Box::new(place))
    }
}
