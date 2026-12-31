//! The prefixes in force, and the text that they take together.

use iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;

use crate::ReadError;

/// The prefixes and the base in force.
///
/// A short relative reference stands for a namespace as long as the base, so
/// the namespaces are counted as they are resolved and not as they are written.
#[derive(Clone)]
pub(super) struct PrefixTable {
    // bounded: by the prefix count and by `limit`.
    map: PrefixMap,
    /// The labels and namespaces of `map`.
    bytes: usize,
    limit: usize,
}

impl PrefixTable {
    /// Room for 16,000 namespaces of 250 bytes.
    pub(super) const DEFAULT_LIMIT: usize = 4 << 20;

    pub(super) fn new() -> Self {
        Self {
            // Turtle and TriG allow a later directive to rebind a label.
            map: PrefixMap::new(RedeclarationPolicy::Replace),
            bytes: 0,
            limit: Self::DEFAULT_LIMIT,
        }
    }

    pub(super) const fn map(&self) -> &PrefixMap {
        &self.map
    }

    pub(super) const fn set_limit(&mut self, bytes: usize) {
        self.limit = bytes;
    }

    pub(super) fn set_base(&mut self, base: Iri<String>) {
        self.map.set_base(Some(base));
    }

    fn bytes_of(binding: &PrefixBinding) -> usize {
        binding.label().as_str().len() + binding.namespace().as_str().len()
    }

    /// How long the namespace of `label` may be. What `label` stands for now
    /// makes room.
    pub(super) fn room(&self, label: &PrefixLabel<String>) -> Result<usize, ReadError> {
        let replaced = self.map.get(label.as_str()).map_or(0, Self::bytes_of);
        let kept = self.bytes - replaced + label.as_str().len();
        self.limit.checked_sub(kept).ok_or_else(|| self.exceeded())
    }

    /// Bind `label` to `namespace`, for which there is [`Self::room`].
    pub(super) fn declare(
        &mut self,
        label: PrefixLabel<String>,
        namespace: Iri<String>,
    ) -> Result<(), ReadError> {
        let replaced = self.map.get(label.as_str()).map_or(0, Self::bytes_of);
        let bytes = label.as_str().len() + namespace.as_str().len();
        // Replace policy: redeclaration never fails.
        self.map
            .declare(label, namespace)
            .map_err(|_| ReadError::Syntax("prefix declaration"))?;
        self.bytes = self.bytes - replaced + bytes;
        Ok(())
    }

    pub(super) const fn exceeded(&self) -> ReadError {
        ReadError::NamespaceLimit { limit: self.limit }
    }
}
