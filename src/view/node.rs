//! Borrowed IRIs and blank nodes.

use iri_rfc3987::{Iri, IriParseError};
use rdf_structural_model::ModelError;

/// A borrowed absolute IRI that is known to be valid.
///
/// Holding the value is the proof of validation, so writers copy its text
/// without checking it again. It is free to obtain from an [`Iri`], which is
/// validated already. [`Self::parse`] validates text once; keep the view, or
/// an `Iri`, to reuse that result. [`Self::new_unchecked`] is the only way
/// around validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IriView<'a>(&'a str);

impl<'a> IriView<'a> {
    /// Validate `text` as an absolute IRI.
    ///
    /// # Errors
    /// Returns the parser's error when `text` is not an absolute IRI.
    pub fn parse(text: &'a str) -> Result<Self, IriParseError> {
        Iri::parse(text).map(|iri| Self(iri.as_str()))
    }

    /// Take `text` as an IRI without validating it.
    ///
    /// For text that another component has validated already. The writer
    /// copies it as it is: a `>` or a line break in it corrupts the output,
    /// and an otherwise invalid IRI makes a document that readers refuse.
    #[must_use]
    pub const fn new_unchecked(text: &'a str) -> Self {
        Self(text)
    }

    /// The IRI's text.
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// A borrowed blank node: a label within a scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlankNodeView<'a> {
    scope: IriView<'a>,
    label: &'a str,
}

impl<'a> BlankNodeView<'a> {
    /// Name the node `label` in `scope`.
    ///
    /// # Errors
    /// Returns [`ModelError::EmptyBlankNode`] for an empty label. Any
    /// other label is written in an encoded form.
    pub const fn try_new(scope: IriView<'a>, label: &'a str) -> Result<Self, ModelError> {
        if label.is_empty() {
            return Err(ModelError::EmptyBlankNode);
        }
        Ok(Self { scope, label })
    }

    /// The scope that the label belongs to.
    #[must_use]
    pub const fn scope(self) -> IriView<'a> {
        self.scope
    }

    /// The label within its scope, without `_:`.
    #[must_use]
    pub const fn label(self) -> &'a str {
        self.label
    }
}
