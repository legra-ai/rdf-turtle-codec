//! Which version of RDF a statement needs.

use rdf_structural_model::{LiteralFacets, Term, Triple};

use crate::RdfVersion;

impl RdfVersion {
    /// The first version that has all features of `triple`: RDF 1.2 for a
    /// triple term or a literal with a base direction, and else RDF 1.1.
    #[must_use]
    pub fn of_triple(triple: &Triple) -> Self {
        match triple.object() {
            Term::Triple(_) => Self::V12,
            Term::Literal(literal) => match literal.metadata().facets() {
                LiteralFacets::Directional { .. } => Self::V12,
                LiteralFacets::None | LiteralFacets::Language(_) => Self::V11,
            },
            Term::Iri(_) | Term::BlankNode(_) => Self::V11,
            Term::Extension(never) => match *never {},
        }
    }
}
