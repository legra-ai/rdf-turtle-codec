//! Borrowed literals and language tags.

use rdf_structural_model::{
    BaseDirection, DatatypeOrigin, LanguageTag, ModelError, RDF_DIR_LANG_STRING, RDF_LANG_STRING,
    XSD_STRING,
};

use super::IriView;

/// A borrowed language tag that is known to be well-formed BCP 47.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LanguageView<'a>(&'a str);

impl<'a> LanguageView<'a> {
    /// Validate `text` as a language tag.
    ///
    /// # Errors
    /// Returns [`ModelError::InvalidLanguageTag`] for a malformed tag.
    pub fn parse(text: &'a str) -> Result<Self, ModelError> {
        LanguageTag::try_new(text).map(|_| Self(text))
    }

    /// Take `text` as a language tag without validating it.
    ///
    /// For text that another component has validated already. The writer
    /// copies it as it is, so a malformed tag corrupts the output.
    #[must_use]
    pub const fn new_unchecked(text: &'a str) -> Self {
        Self(text)
    }

    /// The tag in its original spelling.
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// What a literal carries besides its lexical form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LiteralAnnotation<'a> {
    /// `xsd:string`, which the syntax leaves out.
    String,
    /// `xsd:string`, written out on request.
    WrittenString,
    Datatype(IriView<'a>),
    Language(LanguageView<'a>),
    Directional(LanguageView<'a>, BaseDirection),
}

/// A borrowed literal. The lexical form may hold any text; the writer
/// escapes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LiteralView<'a> {
    lexical: &'a str,
    annotation: LiteralAnnotation<'a>,
}

impl<'a> LiteralView<'a> {
    /// An `xsd:string` literal.
    #[must_use]
    pub const fn string(lexical: &'a str) -> Self {
        Self::annotated(lexical, LiteralAnnotation::String)
    }

    /// A literal with a datatype, which may be `xsd:string`.
    ///
    /// # Errors
    /// Returns [`ModelError::InconsistentLiteralFacets`] for
    /// `rdf:langString` and `rdf:dirLangString`, which need a language tag.
    #[inline]
    pub fn typed(lexical: &'a str, datatype: IriView<'a>) -> Result<Self, ModelError> {
        if matches!(datatype.as_str(), RDF_LANG_STRING | RDF_DIR_LANG_STRING) {
            return Err(ModelError::InconsistentLiteralFacets);
        }
        Ok(Self::annotated(
            lexical,
            LiteralAnnotation::Datatype(datatype),
        ))
    }

    /// A language-tagged string.
    #[must_use]
    pub const fn language_tagged(lexical: &'a str, language: LanguageView<'a>) -> Self {
        Self::annotated(lexical, LiteralAnnotation::Language(language))
    }

    /// An RDF 1.2 directional language-tagged string.
    #[must_use]
    pub const fn directional(
        lexical: &'a str,
        language: LanguageView<'a>,
        direction: BaseDirection,
    ) -> Self {
        Self::annotated(lexical, LiteralAnnotation::Directional(language, direction))
    }

    /// Write `xsd:string` out if `origin` is [`DatatypeOrigin::Written`]:
    /// `"a"^^xsd:string` instead of `"a"`. By default, and with
    /// [`DatatypeOrigin::Implied`] or `None`, it is left out. No other
    /// literal changes. This takes what a reader's `datatype_origin` returns.
    #[must_use]
    pub fn with_datatype_origin(mut self, origin: impl Into<Option<DatatypeOrigin>>) -> Self {
        let is_string = match self.annotation {
            LiteralAnnotation::String | LiteralAnnotation::WrittenString => true,
            LiteralAnnotation::Datatype(datatype) => datatype.as_str() == XSD_STRING,
            LiteralAnnotation::Language(_) | LiteralAnnotation::Directional(..) => false,
        };
        if is_string {
            self.annotation = match origin.into() {
                Some(DatatypeOrigin::Written) => LiteralAnnotation::WrittenString,
                Some(DatatypeOrigin::Implied) | None => LiteralAnnotation::String,
            };
        }
        self
    }

    /// The exact lexical form, not escaped.
    #[must_use]
    pub const fn lexical(self) -> &'a str {
        self.lexical
    }

    pub(super) const fn annotated(lexical: &'a str, annotation: LiteralAnnotation<'a>) -> Self {
        Self {
            lexical,
            annotation,
        }
    }

    pub(crate) const fn annotation(&self) -> &LiteralAnnotation<'a> {
        &self.annotation
    }
}
