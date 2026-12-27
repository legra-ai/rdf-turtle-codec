//! [`TermWriter`] — single terms.

use std::collections::BTreeSet;

use iri_namespace::{Abbreviation, PrefixBinding, PrefixMap};
use iri_rfc3987::Iri;
use rdf_canonical_form::{SubjectTree, Value};
use rdf_structural_model::{BlankNodeId, Literal, LiteralFacets, Subject, Term, Triple};

use super::{DocumentError, NAMES, full_iri::FullIri, string::QuotedString};
use crate::{LiteralStyle, RdfVersion};

/// Writes terms with the prefixes of a document.
#[derive(Debug)]
pub(super) struct TermWriter<'a> {
    prefixes: &'a PrefixMap,
    version: RdfVersion,
    // bounded: some of the declared prefixes.
    used: BTreeSet<&'a str>,
}

impl<'a> TermWriter<'a> {
    pub(super) const RDF_TYPE: &'static str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
    /// The empty list.
    pub(super) const RDF_NIL: &'static str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
    pub(super) const XSD_STRING: &'static str = "http://www.w3.org/2001/XMLSchema#string";

    pub(super) const fn new(prefixes: &'a PrefixMap, version: RdfVersion) -> Self {
        Self {
            prefixes,
            version,
            used: BTreeSet::new(),
        }
    }

    /// The prefixes that the document has names with, in block order.
    pub(super) fn used(&self) -> impl Iterator<Item = &'a PrefixBinding> {
        let mut bindings = self.prefixes.in_block_order();
        bindings.retain(|binding| self.used.contains(binding.label().as_str()));
        bindings.into_iter()
    }

    pub(super) const fn version(&self) -> RdfVersion {
        self.version
    }

    pub(super) fn iri(&mut self, iri: &Iri<String>) -> String {
        if let Some(full) = FullIri::needed_for(iri.as_str()) {
            return full.text();
        }
        let (syntax, policy) = NAMES;
        let prefixes = self.prefixes;
        let name = prefixes.abbreviate_with(iri, syntax, policy);
        match &name {
            Abbreviation::Prefixed { prefix, .. } => {
                let binding = prefixes.get(prefix.as_str());
                self.used.extend(binding.map(|it| it.label().as_str()));
                name.render(syntax)
            }
            // `NAMES` never makes a reference to a base.
            Abbreviation::Full { .. } | Abbreviation::Relative(_) => {
                ["<", iri.as_str(), ">"].concat()
            }
        }
    }

    /// A property: `a` for `rdf:type`.
    pub(super) fn verb(&mut self, predicate: &Iri<String>) -> String {
        if predicate.as_str() == Self::RDF_TYPE {
            "a".to_owned()
        } else {
            self.iri(predicate)
        }
    }

    /// The top-level subject of a tree.
    pub(super) fn subject(&mut self, tree: &SubjectTree) -> String {
        match (tree.subject(tree.top()), tree.label(tree.top())) {
            (Subject::Iri(iri), _) => self.iri(iri),
            (_, Some(label)) => format!("_:{label}"),
            (_, None) => "[]".to_owned(),
        }
    }

    /// The name of a graph.
    pub(super) fn name(&mut self, name: &Subject) -> String {
        match name {
            Subject::Iri(iri) => self.iri(iri),
            Subject::BlankNode(node) => Self::label(node),
            Subject::Extension(never) => match *never {},
        }
    }

    /// A value that is not nested. The empty list is `()` here. As a subject,
    /// as a property and in a triple term, where Turtle has no lists, it is an
    /// IRI like any other.
    pub(super) fn value(&mut self, value: &Value) -> Result<String, DocumentError> {
        match value {
            Value::Iri(iri) if iri.as_str() == Self::RDF_NIL => Ok("()".to_owned()),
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

    fn triple(&mut self, triple: &Triple) -> Result<String, DocumentError> {
        if self.version == RdfVersion::V11 {
            return Err(DocumentError::RequiresRdf12 {
                term: "a triple term".to_owned(),
            });
        }
        let subject = self.name(triple.subject());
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

    fn literal(&mut self, literal: &Literal<String>) -> Result<String, DocumentError> {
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
