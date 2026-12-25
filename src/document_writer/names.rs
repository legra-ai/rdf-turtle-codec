//! Which IRIs of a statement the document has as names.

use iri_rfc3987::Iri;
use rdf_structural_model::{LiteralFacets, Subject, Term, Triple};

use super::{DocumentWriter, term::TermWriter};
use crate::LiteralStyle;

/// Where a name stands in a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameRole {
    /// The subject.
    Subject,
    /// The property.
    Property,
    /// The object.
    Object,
    /// The datatype of a literal.
    Datatype,
}

impl DocumentWriter<'_> {
    /// Call `see` with every IRI of `triple` that the document shows, those
    /// of triple terms included. Their namespaces are the ones to declare.
    ///
    /// The document does not show `rdf:type` as a property, which is `a`, nor
    /// the datatype of a literal that needs none, nor `rdf:nil` as an object,
    /// which is `()`. The IRIs of an RDF list are
    /// reported, although a list in parentheses does not show them: a single
    /// statement does not tell whether it is part of one.
    pub fn names<'t>(triple: &'t Triple, see: &mut dyn FnMut(NameRole, &'t Iri<String>)) {
        let is_empty_list =
            matches!(triple.object(), Term::Iri(iri) if iri.as_str() == TermWriter::RDF_NIL);
        Self::names_of_term(triple, &mut |role, iri| {
            if !(is_empty_list && role == NameRole::Object) {
                see(role, iri);
            }
        });
    }

    /// The names of a statement in which `rdf:nil` is a name, as in a triple
    /// term.
    fn names_of_term<'t>(triple: &'t Triple, see: &mut dyn FnMut(NameRole, &'t Iri<String>)) {
        if let Subject::Iri(iri) = triple.subject() {
            see(NameRole::Subject, iri);
        }
        if triple.predicate().as_str() != TermWriter::RDF_TYPE {
            see(NameRole::Property, triple.predicate());
        }
        match triple.object() {
            Term::Iri(iri) => see(NameRole::Object, iri),
            Term::Literal(literal) => {
                let datatype = literal.metadata().datatype();
                let is_shown = matches!(literal.metadata().facets(), LiteralFacets::None)
                    && datatype.as_str() != TermWriter::XSD_STRING
                    && !LiteralStyle::Shorthand.is_bare(literal.lexical(), datatype.as_str());
                if is_shown {
                    see(NameRole::Datatype, datatype);
                }
            }
            Term::Triple(nested) => Self::names_of_term(nested, see),
            Term::BlankNode(_) => {}
            Term::Extension(never) => match *never {},
        }
    }
}
