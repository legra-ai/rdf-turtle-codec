//! The prefixes of a document: declared by the caller, or by the writer when
//! a statement first uses them.

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use tokio::io::AsyncWrite;

use super::TurtleWriter;
use crate::WriteError;
#[cfg(doc)]
use crate::{MAX_GENERATED_NAMESPACE_BYTES, TurtleEncoder, WriterLimits};

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
    /// Use `prefixes` without declaring them, for a sink that has the
    /// declarations already: see [`TurtleEncoder::with_declared_prefixes`].
    #[must_use]
    pub fn with_declared_prefixes(mut self, prefixes: &PrefixMap) -> Self {
        self.encoder = self.encoder.with_declared_prefixes(prefixes);
        self
    }

    /// Abbreviate with `prefixes` and declare each one just before the first
    /// statement that uses it, so a document declares only what it uses and
    /// is still written as a stream.
    ///
    /// The document declares at most [`WriterLimits::prefixes`] of them, and
    /// writes the IRIs of further ones in full. No declaration fits inside
    /// `[ … ]`, so names there use only prefixes that are already declared.
    /// The declarations count towards [`WriterLimits::item_bytes`] of that
    /// statement. Bindings that Turtle cannot declare are left out. So are those of a
    /// prefix that the writer already has.
    ///
    /// ```
    /// use iri_namespace::{PrefixLabel, PrefixMap};
    /// use iri_rfc3987::Iri;
    /// use rdf_structural_model::{Subject, Term, Triple};
    /// use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriterLimits};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let mut known = PrefixMap::default();
    /// for (label, namespace) in [("ex", "http://example.com/"), ("unused", "urn:u:")] {
    ///     let label = PrefixLabel::try_new(label.to_owned())?;
    ///     known.declare(label, Iri::<String>::known(namespace))?;
    /// }
    /// let limits = WriterLimits { item_bytes: 4096.try_into()?, prefixes: 256 };
    /// let scope = Iri::<String>::known("urn:scope");
    /// let mut writer = TurtleWriter::with_limits(Vec::new(), scope, RdfVersion::V11, limits)
    ///     .with_known_prefixes(&known);
    /// let iri = |text| Iri::<String>::known(text);
    /// let triple = Triple::new(
    ///     Subject::Iri(iri("http://example.com/s")),
    ///     iri("http://example.com/p"),
    ///     Term::Iri(iri("urn:o")),
    /// );
    /// writer.write_triple(&triple).await?;
    /// let text = String::from_utf8(writer.finish().await?)?;
    /// assert_eq!(text, "PREFIX ex: <http://example.com/>\nex:s ex:p <urn:o> .\n");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_known_prefixes(mut self, prefixes: &PrefixMap) -> Self {
        self.encoder = self.encoder.with_known_prefixes(prefixes);
        self
    }

    /// Make up a prefix for a namespace that has none, and declare it just
    /// before the first statement that uses it. The document gets at most
    /// `limit` such prefixes, within [`WriterLimits::prefixes`].
    ///
    /// Give the writer its known prefixes first: they win, and their labels
    /// are never made up. The namespace of an IRI ends at its last `#`, or
    /// else its last `/`, and a label comes from its words, as
    /// [`PrefixNamer`](iri_namespace::PrefixNamer) says. Labels depend on the
    /// order of the statements. An IRI is still written in full when the rest
    /// of it is empty or needs an escape, when it has neither separator, when
    /// its namespace is longer than [`MAX_GENERATED_NAMESPACE_BYTES`], and
    /// inside `[ … ]` if its namespace was not used before.
    ///
    /// ```
    /// use iri_rfc3987::Iri;
    /// use rdf_structural_model::{Subject, Term, Triple};
    /// use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriterLimits};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let limits = WriterLimits { item_bytes: 4096.try_into()?, prefixes: 256 };
    /// let scope = Iri::<String>::known("urn:scope");
    /// let mut writer = TurtleWriter::with_limits(Vec::new(), scope, RdfVersion::V11, limits)
    ///     .with_generated_prefixes(100);
    /// let iri = |text| Iri::<String>::known(text);
    /// let triple = Triple::new(
    ///     Subject::Iri(iri("https://example.com/orders/o1")),
    ///     iri("https://example.com/vocab/shipping#to"),
    ///     Term::Iri(iri("https://example.com/orders/o2")),
    /// );
    /// writer.write_triple(&triple).await?;
    /// let text = String::from_utf8(writer.finish().await?)?;
    /// assert_eq!(
    ///     text,
    ///     "PREFIX orders: <https://example.com/orders/>\n\
    ///      PREFIX shipping: <https://example.com/vocab/shipping#>\n\
    ///      orders:o1 shipping:to orders:o2 .\n"
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_generated_prefixes(mut self, limit: usize) -> Self {
        self.encoder = self.encoder.with_generated_prefixes(limit);
        self
    }

    /// Start the document with the declarations of `prefixes`, in that order.
    ///
    /// For a document that has all its declarations at its start, store its
    /// body first and use [`Self::with_deferred_header`], or write it twice:
    /// first to [`tokio::io::sink`] and end it with
    /// [`Self::finish_with_prefixes`], then for real with the prefixes that
    /// this returned. No declaration then divides the statements of a subject
    /// or a graph, and names inside `[ … ]` can use every prefix.
    ///
    /// Those beyond [`WriterLimits::prefixes`], or with a label that Turtle
    /// does not accept, are left out. The declarations do not count for
    /// [`WriterLimits::item_bytes`]. A document without items stays empty.
    ///
    /// ```
    /// use iri_rfc3987::Iri;
    /// use rdf_structural_model::{Subject, Term, Triple};
    /// use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriterLimits};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let limits = WriterLimits { item_bytes: 4096.try_into()?, prefixes: 256 };
    /// let scope = Iri::<String>::known("urn:scope");
    /// let iri = |text| Iri::<String>::known(text);
    /// let triples = ["https://example.com/b/1", "https://example.com/a/2"].map(|object| {
    ///     Triple::new(Subject::Iri(iri("urn:s")), iri("urn:p"), Term::Iri(iri(object)))
    /// });
    ///
    /// let mut trial =
    ///     TurtleWriter::with_limits(tokio::io::sink(), scope.clone(), RdfVersion::V11, limits)
    ///         .with_generated_prefixes(100);
    /// for triple in &triples {
    ///     trial.write_triple(triple).await?;
    /// }
    /// let (_, prefixes) = trial.finish_with_prefixes().await?;
    ///
    /// let mut writer = TurtleWriter::with_limits(Vec::new(), scope, RdfVersion::V11, limits)
    ///     .with_prefixes(&prefixes);
    /// for triple in &triples {
    ///     writer.write_triple(triple).await?;
    /// }
    /// assert_eq!(
    ///     String::from_utf8(writer.finish().await?)?,
    ///     "PREFIX a: <https://example.com/a/>\n\
    ///      PREFIX b: <https://example.com/b/>\n\
    ///      <urn:s> <urn:p> b:1 , a:2 .\n"
    /// );
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_prefixes(mut self, prefixes: &PrefixMap) -> Self {
        self.encoder = self.encoder.with_prefixes(prefixes);
        self
    }

    /// As [`Self::finish`], and return the prefixes that the document
    /// declares, the shorter ones first. A prefix that was declared again has
    /// its last namespace.
    ///
    /// # Errors
    ///
    /// As [`Self::finish`].
    pub async fn finish_with_prefixes(mut self) -> Result<(W, PrefixMap), WriteError> {
        self.end().await?;
        let prefixes = self.encoder.declared_prefixes();
        Ok((self.sink, prefixes))
    }

    /// Write a prefix declaration before using its binding in later items.
    ///
    /// An empty label sets the default prefix. The label must also be a
    /// Turtle `PN_PREFIX`. Redeclaring a label replaces the mapping after a
    /// successful write, but a deferred header has one namespace for each and
    /// refuses another one.
    pub async fn write_prefix<T: AsRef<str>>(
        &mut self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.encode_prefix(label, namespace, text))?;
        self.emit().await
    }
}
