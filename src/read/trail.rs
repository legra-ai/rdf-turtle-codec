//! [`Trail`] — finds what each comment belongs to.

use iri_rfc3987::Iri;
use rdf_canonical_form::{Comment, CommentPlace, DocumentPlace, GraphPlace};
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
    /// The start of a graph block, with its name unless it is of the default
    /// graph.
    OpenGraph(Option<Subject>),
    CloseGraph(Option<Subject>),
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
    /// The name of the graph whose block is open.
    graph: Option<Subject>,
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
            graph: None,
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
            // What nests is named by a later mark. A block of the default
            // graph is not written, so what is above it is about what comes
            // first in it.
            let is_open = matches!(mark.sight, Sight::Nested { .. } | Sight::OpenGraph(None));
            if !is_open {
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
            let place = beside.unwrap_or_else(|| self.above(&mark.sight));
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
        let is_over = matches!(
            last.sight,
            Sight::End(_) | Sight::Directive(_) | Sight::CloseGraph(_)
        );
        if is_over && !is_on_line(&last) {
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
            Sight::OpenGraph(Some(name)) => {
                return Some(DocumentPlace::OfGraph(
                    Box::new(name.clone()),
                    GraphPlace::Line,
                ));
            }
            other => return Some(self.above(other)),
        };
        Some(self.in_graph(place))
    }

    /// A place in the graph whose block is open.
    fn in_graph(&self, place: CommentPlace) -> DocumentPlace {
        let place = Box::new(place);
        match &self.graph {
            None => DocumentPlace::Graph(place),
            Some(name) => DocumentPlace::InGraph(Box::new(name.clone()), place),
        }
    }

    /// The place of a comment above `sight`.
    fn above(&self, sight: &Sight) -> DocumentPlace {
        self.in_graph(match sight {
            Sight::Subject(subject) => CommentPlace::Subject(subject.clone()),
            Sight::Property(subject, property) => {
                CommentPlace::Property(subject.clone(), property.clone())
            }
            Sight::Value(triple) | Sight::Open(triple) | Sight::Closed(triple) => {
                CommentPlace::Value(triple.clone())
            }
            Sight::End(subject) => CommentPlace::End(subject.clone()),
            Sight::OpenGraph(Some(name)) => {
                return DocumentPlace::OfGraph(Box::new(name.clone()), GraphPlace::Above);
            }
            Sight::CloseGraph(name) => {
                return name.clone().map_or(DocumentPlace::End, |name| {
                    DocumentPlace::OfGraph(Box::new(name), GraphPlace::End)
                });
            }
            Sight::Directive(Some(namespace)) => {
                return DocumentPlace::Prefix(namespace.clone());
            }
            Sight::Directive(None) | Sight::Nested { .. } | Sight::OpenGraph(None) => {
                return DocumentPlace::Start;
            }
            Sight::Finish => return DocumentPlace::End,
        })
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
            Sight::OpenGraph(None) => return,
            Sight::OpenGraph(name) => self.graph.clone_from(name),
            Sight::CloseGraph(_) => self.graph = None,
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
