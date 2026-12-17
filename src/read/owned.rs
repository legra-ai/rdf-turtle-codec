//! Owned copies of lent items.

use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, LanguageTag, Literal, LiteralFacets, LiteralMetadata,
    Quad, Subject, Term, Triple,
};

use super::ReadError;

/// Copy a lent value into one that owns its text. Every part was validated
/// when it was read; only a language tag is checked again, since its owned
/// form has no unchecked constructor.
pub(super) trait IntoOwned {
    type Owned;

    fn into_owned(self) -> Result<Self::Owned, ReadError>;
}

fn invalid(_: rdf_structural_model::ModelError) -> ReadError {
    ReadError::Syntax("term held by the reader")
}

impl IntoOwned for BlankNodeId<&str> {
    type Owned = BlankNodeId;

    fn into_owned(self) -> Result<BlankNodeId, ReadError> {
        BlankNodeId::try_new(self.scope().to_owned(), self.label().to_owned()).map_err(invalid)
    }
}

impl IntoOwned for Literal<&str> {
    type Owned = Literal;

    fn into_owned(self) -> Result<Literal, ReadError> {
        let metadata = self.metadata();
        let language = |tag: &LanguageTag<&str>| {
            LanguageTag::try_new(tag.as_str().to_owned()).map_err(invalid)
        };
        let facets = match metadata.facets() {
            LiteralFacets::None => LiteralFacets::None,
            LiteralFacets::Language(tag) => LiteralFacets::Language(language(tag)?),
            LiteralFacets::Directional {
                language: tag,
                direction,
            } => LiteralFacets::Directional {
                language: language(tag)?,
                direction: *direction,
            },
        };
        let metadata = LiteralMetadata::new(metadata.datatype().to_owned(), facets);
        Literal::try_new(self.lexical().to_owned(), metadata).map_err(invalid)
    }
}

impl IntoOwned for Subject<&str> {
    type Owned = Subject;

    fn into_owned(self) -> Result<Subject, ReadError> {
        Ok(match self {
            Self::Iri(iri) => Subject::Iri(iri.to_owned()),
            Self::BlankNode(blank) => Subject::BlankNode(blank.into_owned()?),
            Self::Extension(never) => match never {},
        })
    }
}

impl IntoOwned for Term<&str> {
    type Owned = Term;

    fn into_owned(self) -> Result<Term, ReadError> {
        Ok(match self {
            Self::Iri(iri) => Term::Iri(iri.to_owned()),
            Self::BlankNode(blank) => Term::BlankNode(blank.into_owned()?),
            Self::Literal(literal) => Term::Literal(literal.into_owned()?),
            Self::Triple(triple) => Term::triple((*triple).into_owned()?),
            Self::Extension(never) => match never {},
        })
    }
}

impl IntoOwned for Triple<&str> {
    type Owned = Triple;

    fn into_owned(self) -> Result<Triple, ReadError> {
        let (subject, predicate, object) = self.into_parts();
        Ok(Triple::new(
            subject.into_owned()?,
            predicate.to_owned(),
            object.into_owned()?,
        ))
    }
}

impl IntoOwned for GraphName<&str> {
    type Owned = GraphName;

    fn into_owned(self) -> Result<GraphName, ReadError> {
        Ok(match self {
            Self::Default => GraphName::Default,
            Self::Iri(iri) => GraphName::Iri(iri.to_owned()),
            Self::BlankNode(blank) => GraphName::BlankNode(blank.into_owned()?),
            Self::Extension(never) => match never {},
        })
    }
}

impl IntoOwned for DatasetItem<&str> {
    type Owned = DatasetItem;

    fn into_owned(self) -> Result<DatasetItem, ReadError> {
        Ok(match self {
            Self::Graph(graph) => DatasetItem::Graph(graph.into_owned()?),
            Self::Quad(quad) => {
                let (triple, graph) = quad.into_parts();
                DatasetItem::Quad(Quad::new(triple.into_owned()?, graph.into_owned()?))
            }
        })
    }
}
