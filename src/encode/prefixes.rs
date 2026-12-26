//! The prefixes of a document: declared by the caller, or by the encoder when a
//! statement first uses them, or in another piece of the document.

use iri_namespace::{NameSyntax, PrefixBinding, PrefixLabel, PrefixMap, PrefixSyntax};
use iri_rfc3987::Iri;

use super::{TurtleEncoder, output::ItemOutput};
#[cfg(doc)]
use crate::{TurtleWriter, WriterLimits};
use crate::{WriteError, write_prefixes::PrefixUse};

impl TurtleEncoder {
    /// Use `prefixes` without declaring them: an earlier piece of the document
    /// does. That piece also announces the RDF version, so this one does not.
    ///
    /// The caller vouches for that. A prefix that the document does not declare
    /// with the same namespace makes a wrong document.
    ///
    /// Those beyond [`WriterLimits::prefixes`], or with a label that Turtle does
    /// not accept, are left out, and their IRIs written in full.
    #[must_use]
    pub fn with_declared_prefixes(mut self, prefixes: &PrefixMap) -> Self {
        for binding in prefixes.iter() {
            let label = binding.label();
            if self.prefix_use.has_room_for(label.as_str())
                && NameSyntax::Turtle.accepts_prefix(label)
            {
                self.prefix_use.declare_elsewhere(label.as_str());
                self.bind(binding.clone());
            }
        }
        self.clear_namespaces();
        self.announces_version = false;
        self
    }

    /// Abbreviate with `prefixes` and declare each one just before the first
    /// statement that uses it: see [`TurtleWriter::with_known_prefixes`].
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
    /// before the first statement that uses it, at most `limit` times: see
    /// [`TurtleWriter::with_generated_prefixes`].
    #[must_use]
    pub fn with_generated_prefixes(mut self, limit: usize) -> Self {
        self.prefix_use.generate(limit, &self.prefixes);
        self
    }

    /// Start the document with the declarations of `prefixes`, in that order:
    /// see [`TurtleWriter::with_prefixes`].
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

    /// The prefixes that the document declares so far, the shorter ones first.
    /// A prefix that was declared again has its last namespace.
    #[must_use]
    pub fn declared_prefixes(&self) -> PrefixMap {
        self.prefix_use.declared_in(&self.prefixes)
    }

    /// Bind the prefixes generated for the item being encoded, and say whether
    /// there are any.
    pub(super) fn bind_generated(&mut self) -> bool {
        let wanted = self.prefix_use.name_wanted();
        let any = !wanted.is_empty();
        for binding in wanted {
            let namespace = binding.namespace().as_str().to_owned();
            self.bind(binding);
            self.namespaces.add(&self.prefixes, &namespace);
            self.trig_namespaces.add(&self.prefixes, &namespace);
        }
        any
    }

    /// Append a prefix declaration, for the IRIs of later items.
    ///
    /// An empty label sets the default prefix. The label must also be a
    /// Turtle `PN_PREFIX`. Declaring a label again replaces its namespace.
    ///
    /// # Errors
    ///
    /// The label is not one of Turtle, or a limit is exceeded. After
    /// [`Self::with_deferred_header`] also [`WriteError::InvalidPrefix`] if the
    /// label has another namespace already, because a header has one for each.
    pub fn encode_prefix<T: AsRef<str>>(
        &mut self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        if self.prefix_use.is_deferred() {
            self.check_for_header(label, namespace)?;
        } else {
            let mut output = ItemOutput::after(text);
            let encoded = self.declaration(label, namespace, &mut output);
            output.keep_if(encoded)?;
            self.started = true;
            self.group.close();
        }
        self.clear_namespaces();
        self.bind(PrefixBinding::new(
            label.to_owned_label(),
            namespace.clone(),
        ));
        self.prefix_use.declare(label.as_str());
        Ok(())
    }

    fn declaration<T: AsRef<str>>(
        &mut self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        let closing = self.group.closing();
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        self.check_prefix(label)?;
        let mut encoder = self.start_item(NameSyntax::Turtle, closing, output)?;
        let declaration =
            PrefixSyntax::Sparql.format_declaration(label.as_str(), namespace.as_str());
        encoder.push(&declaration)?;
        encoder.push("\n")
    }

    /// Whether the document can declare `label`.
    pub(super) fn check_prefix<T: AsRef<str>>(
        &self,
        label: &PrefixLabel<T>,
    ) -> Result<(), WriteError> {
        if !self.prefix_use.has_room_for(label.as_str()) {
            return Err(WriteError::PrefixLimit {
                limit: self.limits.prefixes,
            });
        }
        if !NameSyntax::Turtle.accepts_prefix(label) {
            return Err(WriteError::InvalidPrefix);
        }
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
