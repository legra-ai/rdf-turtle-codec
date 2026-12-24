//! [`TermWriter`] — single terms.

use iri_namespace::PrefixMap;
use iri_rfc3987::Iri;
use rdf_canonical_form::{SubjectTree, Value};
use rdf_structural_model::{BlankNodeId, Literal, LiteralFacets, Subject, Term, Triple};

use super::{DocumentError, NAMES, string::QuotedString};
use crate::{LiteralStyle, RdfVersion};

/// Writes terms with the prefixes of a document.
#[derive(Debug)]
pub(super) struct TermWriter<'a> {
    prefixes: &'a PrefixMap,
    version: RdfVersion,
}

impl<'a> TermWriter<'a> {
    pub(super) const RDF_TYPE: &'static str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
    pub(super) const XSD_STRING: &'static str = "http://www.w3.org/2001/XMLSchema#string";

    pub(super) const fn new(prefixes: &'a PrefixMap, version: RdfVersion) -> Self {
        Self { prefixes, version }
    }

    pub(super) const fn prefixes(&self) -> &'a PrefixMap {
        self.prefixes
    }

    pub(super) const fn version(&self) -> RdfVersion {
        self.version
    }

    pub(super) fn iri(&self, iri: &Iri<String>) -> String {
        let (syntax, policy) = NAMES;
        self.prefixes
            .abbreviate_with(iri, syntax, policy)
            .render(syntax)
    }

    /// A property: `a` for `rdf:type`.
    pub(super) fn verb(&self, predicate: &Iri<String>) -> String {
        if predicate.as_str() == Self::RDF_TYPE {
            "a".to_owned()
        } else {
            self.iri(predicate)
        }
    }

    /// The top-level subject of a tree.
    pub(super) fn subject(&self, tree: &SubjectTree) -> String {
        match (tree.subject(tree.top()), tree.label(tree.top())) {
            (Subject::Iri(iri), _) => self.iri(iri),
            (_, Some(label)) => format!("_:{label}"),
            (_, None) => "[]".to_owned(),
        }
    }

    /// A value that is not nested.
    pub(super) fn value(&self, value: &Value) -> Result<String, DocumentError> {
        match value {
            Value::Iri(iri) => Ok(self.iri(iri)),
            Value::Literal(literal) => self.literal(literal),
            Value::Triple(triple) => self.triple(triple),
            Value::Label(node) => Ok(Self::label(node)),
            Value::Node(_) => unreachable!("a nested node is not a term"),
        }
    }

    fn label(node: &BlankNodeId<String>) -> String {
        format!("_:{}", node.label())
    }

    fn triple(&self, triple: &Triple) -> Result<String, DocumentError> {
        if self.version == RdfVersion::V11 {
            return Err(DocumentError::RequiresRdf12 {
                term: "a triple term".to_owned(),
            });
        }
        let subject = match triple.subject() {
            Subject::Iri(iri) => self.iri(iri),
            Subject::BlankNode(node) => Self::label(node),
            Subject::Extension(never) => match *never {},
        };
        let object = match triple.object() {
            Term::Iri(iri) => self.iri(iri),
            Term::BlankNode(node) => Self::label(node),
            Term::Literal(literal) => self.literal(literal)?,
            Term::Triple(nested) => self.triple(nested)?,
            Term::Extension(never) => match *never {},
        };
        let verb = self.verb(triple.predicate());
        Ok(format!("<<( {subject} {verb} {object} )>>"))
    }

    fn literal(&self, literal: &Literal<String>) -> Result<String, DocumentError> {
        let datatype = literal.metadata().datatype();
        let mut text = String::new();
        if LiteralStyle::Shorthand.is_bare(literal.lexical(), datatype.as_str()) {
            text.push_str(literal.lexical());
            return Ok(text);
        }
        QuotedString::append(&mut text, literal.lexical());
        match literal.metadata().facets() {
            LiteralFacets::None if datatype.as_str() == Self::XSD_STRING => {}
            LiteralFacets::None => {
                text.push_str("^^");
                text.push_str(&self.iri(datatype));
            }
            LiteralFacets::Language(language) => {
                text.push('@');
                text.push_str(language.as_str());
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                if self.version == RdfVersion::V11 {
                    return Err(DocumentError::RequiresRdf12 {
                        term: format!("a literal with base direction {}", direction.as_str()),
                    });
                }
                text.push('@');
                text.push_str(language.as_str());
                text.push_str("--");
                text.push_str(direction.as_str());
            }
        }
        Ok(text)
    }
}
