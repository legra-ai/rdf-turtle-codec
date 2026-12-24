//! Borrowed triples and quads.

use rdf_structural_model::{DatatypeOrigin, Triple};

use super::{BlankNodeView, IriView, LiteralView};

/// A borrowed subject.
#[derive(Clone, Copy, Debug)]
pub enum SubjectView<'a> {
    Iri(IriView<'a>),
    BlankNode(BlankNodeView<'a>),
}

/// A borrowed object.
#[derive(Clone, Copy, Debug)]
pub enum ObjectView<'a> {
    Iri(IriView<'a>),
    BlankNode(BlankNodeView<'a>),
    Literal(LiteralView<'a>),
    /// An RDF 1.2 triple term.
    Triple(NestedView<'a>),
}

impl ObjectView<'_> {
    /// As [`LiteralView::with_datatype_origin`], for the literal that the
    /// object is or that its innermost triple term has as its object. An
    /// object without a literal stays as it is.
    #[must_use]
    pub fn with_datatype_origin(mut self, origin: impl Into<Option<DatatypeOrigin>>) -> Self {
        match &mut self {
            Self::Literal(literal) => *literal = literal.with_datatype_origin(origin),
            Self::Triple(nested) => nested.origin = origin.into(),
            Self::Iri(_) | Self::BlankNode(_) => {}
        }
        self
    }
}

/// A borrowed graph name.
#[derive(Clone, Copy, Debug)]
pub enum GraphView<'a> {
    Default,
    Iri(IriView<'a>),
    BlankNode(BlankNodeView<'a>),
}

/// A borrowed triple.
#[derive(Clone, Copy, Debug)]
pub struct TripleView<'a> {
    pub(crate) subject: SubjectView<'a>,
    pub(crate) predicate: IriView<'a>,
    pub(crate) object: ObjectView<'a>,
}

impl<'a> TripleView<'a> {
    #[must_use]
    pub const fn new(
        subject: SubjectView<'a>,
        predicate: IriView<'a>,
        object: ObjectView<'a>,
    ) -> Self {
        Self {
            subject,
            predicate,
            object,
        }
    }

    /// As [`ObjectView::with_datatype_origin`], for the object. A triple has
    /// one literal at most, because in RDF a subject is never a literal or a
    /// triple term.
    #[must_use]
    pub fn with_datatype_origin(mut self, origin: impl Into<Option<DatatypeOrigin>>) -> Self {
        self.object = self.object.with_datatype_origin(origin);
        self
    }
}

/// A borrowed quad.
#[derive(Clone, Copy, Debug)]
pub struct QuadView<'a> {
    pub(crate) triple: TripleView<'a>,
    pub(crate) graph: GraphView<'a>,
}

impl<'a> QuadView<'a> {
    #[must_use]
    pub const fn new(triple: TripleView<'a>, graph: GraphView<'a>) -> Self {
        Self { triple, graph }
    }

    /// As [`TripleView::with_datatype_origin`], for the quad's triple.
    #[must_use]
    pub fn with_datatype_origin(mut self, origin: impl Into<Option<DatatypeOrigin>>) -> Self {
        self.triple = self.triple.with_datatype_origin(origin);
        self
    }
}

/// A borrowed dataset item: a quad, or the declaration of a graph that may
/// be empty.
#[derive(Clone, Copy, Debug)]
pub enum DatasetItemView<'a> {
    Graph(GraphView<'a>),
    Quad(QuadView<'a>),
}

/// A borrowed triple term: a [`TripleView`] or a structural triple, viewed
/// one nesting level at a time so that no level is allocated.
#[derive(Clone, Copy, Debug)]
pub struct NestedView<'a> {
    nested: Nested<'a>,
    /// The answer for the innermost object, if the statement gave one.
    origin: Option<DatatypeOrigin>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Nested<'a> {
    View(&'a TripleView<'a>),
    Owned(&'a Triple<String>),
    Lent(&'a Triple<&'a str>),
}

impl<'a> NestedView<'a> {
    pub(super) const fn new(nested: Nested<'a>) -> Self {
        Self {
            nested,
            origin: None,
        }
    }

    /// The triple itself, whose object may nest further.
    #[must_use]
    pub fn triple(self) -> TripleView<'a> {
        let triple = match self.nested {
            Nested::View(triple) => *triple,
            Nested::Owned(triple) => triple.into(),
            Nested::Lent(triple) => triple.into(),
        };
        match self.origin {
            Some(origin) => triple.with_datatype_origin(origin),
            None => triple,
        }
    }
}

impl<'a> From<&'a TripleView<'a>> for NestedView<'a> {
    fn from(triple: &'a TripleView<'a>) -> Self {
        Self::new(Nested::View(triple))
    }
}
