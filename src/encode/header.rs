//! The start of a document, for a body that is encoded first.

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;

use super::{TurtleEncoder, output::ItemOutput};
#[cfg(doc)]
use crate::WriterLimits;
use crate::{WriteError, write_prefixes::PrefixUse};

/// What goes in front of a body that was written with
/// [`TurtleEncoder::with_deferred_header`]: the RDF version if the body needs
/// it, and the prefixes that it uses.
///
/// [`Self::encode`] gives the text, and the body right after it completes the
/// document. It has at most [`WriterLimits::prefixes`] prefixes.
#[derive(Clone, Debug)]
pub struct TurtleHeader {
    // bounded: `WriterLimits::prefixes`.
    prefixes: PrefixMap,
    announces_version: bool,
}

impl TurtleHeader {
    /// The prefixes to declare. Those of [`TurtleEncoder::with_prefixes`] come
    /// first, used or not, and the others in the order of their first use.
    #[must_use]
    pub const fn prefixes(&self) -> &PrefixMap {
        &self.prefixes
    }

    /// Whether the header has a `VERSION "1.2"` line: the body has a term that
    /// RDF 1.1 does not have, and the announcement was not turned off.
    #[must_use]
    pub const fn announces_version(&self) -> bool {
        self.announces_version
    }

    /// Append the version line, if there is one, and the declarations.
    pub fn encode(&self, text: &mut Vec<u8>) {
        if self.announces_version {
            text.extend_from_slice(TurtleEncoder::VERSION_LINE.as_bytes());
        }
        let mut declarations = String::new();
        for binding in self.prefixes.iter() {
            PrefixUse::push_declaration(&mut declarations, binding);
        }
        text.extend_from_slice(declarations.as_bytes());
    }
}

impl TurtleEncoder {
    pub(super) const VERSION_LINE: &str = "VERSION \"1.2\"\n";

    /// Leave the version and all prefix declarations out of the text, and give
    /// them afterwards as [`Self::header`]: for a body that is stored first,
    /// with only the prefixes that it uses at the top of the document.
    ///
    /// Known, generated and declared prefixes work as before, within the same
    /// limits. As no declaration comes in between, none divides the statements
    /// of a subject or a graph, and names inside `[ … ]` can use every prefix.
    ///
    /// ```
    /// use iri_rfc3987::Iri;
    /// use rdf_turtle_codec::{
    ///     IriView, ObjectView, RdfVersion, SubjectView, TripleView, TurtleEncoder, WriterLimits,
    /// };
    ///
    /// let limits = WriterLimits { item_bytes: 4096.try_into()?, prefixes: 256 };
    /// let scope = Iri::<String>::known("urn:scope");
    /// let mut encoder = TurtleEncoder::new(scope, RdfVersion::V12, limits)
    ///     .with_generated_prefixes(100)
    ///     .with_deferred_header();
    ///
    /// let mut body = Vec::new();
    /// for object in ["https://example.com/b/1", "https://example.com/a/2"] {
    ///     let triple = TripleView::new(
    ///         SubjectView::Iri(IriView::parse("urn:s")?),
    ///         IriView::parse("urn:p")?,
    ///         ObjectView::Iri(IriView::parse(object)?),
    ///     );
    ///     encoder.encode_triple(triple, &mut body)?;
    /// }
    /// encoder.finish(&mut body)?;
    ///
    /// let mut document = Vec::new();
    /// encoder.header().encode(&mut document);
    /// document.extend_from_slice(&body);
    /// assert_eq!(
    ///     String::from_utf8(document)?,
    ///     "PREFIX b: <https://example.com/b/>\n\
    ///      PREFIX a: <https://example.com/a/>\n\
    ///      <urn:s> <urn:p> b:1 , a:2 .\n"
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn with_deferred_header(mut self) -> Self {
        self.prefix_use.defer();
        self
    }

    /// What goes in front of everything encoded so far.
    ///
    /// Ask for it after the last item: a later item can need more prefixes, or
    /// the version line. If you ask after each piece, each header fits all
    /// pieces up to there, and starts with the prefixes of the one before.
    ///
    /// It has no prefixes that the document declares elsewhere. Without
    /// [`Self::with_deferred_header`] the text has its declarations already,
    /// and the header is empty.
    #[must_use]
    pub fn header(&self) -> TurtleHeader {
        if !self.prefix_use.is_deferred() {
            return TurtleHeader {
                prefixes: PrefixMap::default(),
                announces_version: false,
            };
        }
        TurtleHeader {
            prefixes: self.prefix_use.declared_here(self.names.prefixes()),
            announces_version: self.announces_version && self.prefix_use.uses_rdf12(),
        }
    }

    /// Leave the declarations and the version that an item needs to the header. `again`
    /// encodes the item once more, if it now has prefixes that were made up.
    pub(super) fn defer_declarations(
        &mut self,
        encoded: Result<(), WriteError>,
        output: &mut ItemOutput<'_>,
        again: impl FnOnce(&mut Self, &mut ItemOutput<'_>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        let encoded = encoded.and_then(|()| {
            if self.bind_generated() {
                again(self, output)
            } else {
                Ok(())
            }
        });
        if encoded.is_err() {
            self.prefix_use.drop_needed();
            // They hold the prefixes that were not declared after all.
            self.names.forget();
            return output.keep_if(encoded);
        }
        self.prefix_use.accept_needed();
        Ok(())
    }

    /// Whether the header can declare `label`, which has one namespace there.
    pub(super) fn check_for_header<T: AsRef<str>>(
        &self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
    ) -> Result<(), WriteError> {
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        self.check_prefix(label)?;
        let other = self.prefix_use.is_declared(label.as_str())
            && self
                .names
                .prefixes()
                .get(label.as_str())
                .is_some_and(|binding| binding.namespace().as_str() != namespace.as_str());
        if other {
            return Err(WriteError::InvalidPrefix);
        }
        Ok(())
    }
}
