//! The prefixes of a document: declared by the caller, or by the writer when
//! a statement first uses them.

use iri_namespace::{NameSyntax, PrefixBinding, PrefixLabel, PrefixMap, PrefixSyntax};
use iri_rfc3987::Iri;
use tokio::io::AsyncWrite;

use super::TurtleWriter;
#[cfg(doc)]
use crate::WriterLimits;
use crate::{WriteError, write_prefixes::PrefixUse};

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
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
        for binding in prefixes.iter() {
            let usable = binding.is_usable_in(NameSyntax::Turtle)
                && self.prefixes.get(binding.label().as_str()).is_none();
            if usable {
                self.bind(binding.clone());
            }
        }
        self.clear_namespaces();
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
    /// of it is empty or needs an escape, when it has neither separator, and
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
        self.prefix_use.generate(limit, &self.prefixes);
        self
    }

    /// Start the document with the declarations of `prefixes`, in that order.
    ///
    /// For a document that has all its declarations at its start, write it
    /// twice: first to [`tokio::io::sink`] and end it with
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
        for binding in prefixes.iter() {
            let label = binding.label();
            let declared = self.prefix_use.is_declared(label.as_str());
            if declared
                || !self.prefix_use.has_room_for(label.as_str())
                || !NameSyntax::Turtle.accepts_prefix(label)
            {
                continue;
            }
            PrefixUse::push_declaration(&mut self.opening, binding);
            self.prefix_use.declare(label.as_str());
            self.bind(binding.clone());
        }
        self.clear_namespaces();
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
        let prefixes = self.prefix_use.declared_in(&self.prefixes);
        Ok((self.sink, prefixes))
    }

    /// Bind the prefixes generated for the item being encoded.
    pub(super) fn bind_generated(&mut self) {
        for binding in self.prefix_use.name_wanted() {
            let namespace = binding.namespace().as_str().to_owned();
            self.bind(binding);
            self.namespaces.add(&self.prefixes, &namespace);
            self.trig_namespaces.add(&self.prefixes, &namespace);
        }
    }

    /// Write a prefix declaration before using its binding in later items.
    ///
    /// An empty label sets the default prefix. The label must also be a
    /// Turtle `PN_PREFIX`. Redeclaring a label replaces the mapping after a
    /// successful write.
    pub async fn write_prefix<T: AsRef<str>>(
        &mut self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
    ) -> Result<(), WriteError> {
        let limit = self.limits.prefixes;
        let closing = self.group.closing();
        let mut encoder = self.encoder(NameSyntax::Turtle, closing)?;
        if !encoder.prefix_use.has_room_for(label.as_str()) {
            return Err(WriteError::PrefixLimit { limit });
        }
        if !NameSyntax::Turtle.accepts_prefix(label) {
            return Err(WriteError::InvalidPrefix);
        }
        let declaration =
            PrefixSyntax::Sparql.format_declaration(label.as_str(), namespace.as_str());
        encoder.push(&declaration)?;
        encoder.push("\n")?;
        self.emit().await?;
        self.group.close();
        self.clear_namespaces();
        self.bind(PrefixBinding::new(
            label.to_owned_label(),
            namespace.clone(),
        ));
        self.prefix_use.declare(label.as_str());
        Ok(())
    }

    fn bind(&mut self, binding: PrefixBinding) {
        self.prefix_use.reserve(binding.label().as_str());
        self.prefixes
            .declare_binding(binding)
            .expect("a replacing map refuses no binding");
    }

    /// Forget which namespaces names were found in.
    pub(super) fn clear_namespaces(&mut self) {
        self.namespaces.clear();
        self.trig_namespaces.clear();
    }
}
