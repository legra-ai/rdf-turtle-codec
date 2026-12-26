//! The prefixes of a document: declared by the caller, or by the writer when
//! a statement first uses them.

use iri_namespace::{NameSyntax, PrefixBinding, PrefixLabel, PrefixMap, PrefixSyntax};
use iri_rfc3987::Iri;
use tokio::io::AsyncWrite;

use super::TurtleWriter;
use crate::WriteError;
#[cfg(doc)]
use crate::WriterLimits;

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
