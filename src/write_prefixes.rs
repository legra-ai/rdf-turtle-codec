//! Which of the writer's prefixes the document declares.

use std::collections::BTreeSet;

use iri_namespace::{PrefixMap, PrefixSyntax};

/// Follows the use of prefixes: a document declares a known one just before
/// the first item that needs it.
pub(super) struct PrefixUse {
    // bounded: `limit`.
    declared: BTreeSet<String>,
    /// Those that the item being encoded needs first.
    // bounded: with `declared`, `limit`.
    needed: Vec<String>,
    limit: usize,
    /// Whether a declaration can go before the item being encoded.
    can_declare: bool,
}

impl PrefixUse {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            declared: BTreeSet::new(),
            needed: Vec::new(),
            limit,
            can_declare: true,
        }
    }

    /// Whether the document may declare `label` within the limit.
    pub(super) fn has_room_for(&self, label: &str) -> bool {
        self.declared.contains(label) || self.declared.len() + self.needed.len() < self.limit
    }

    /// Record a declaration that the document has.
    pub(super) fn declare(&mut self, label: &str) {
        self.declared.insert(label.to_owned());
    }

    /// Start an item. Inside `[ … ]` no declaration can go before it.
    pub(super) fn start_item(&mut self, can_declare: bool) {
        self.can_declare = can_declare;
    }

    /// Whether the item may use `label`. If the document does not declare it
    /// yet, the item needs that first.
    pub(super) fn allows(&mut self, label: &str) -> bool {
        if self.declared.contains(label) || self.needed.iter().any(|needed| needed == label) {
            return true;
        }
        let allowed = self.can_declare && self.has_room_for(label);
        if allowed {
            self.needed.push(label.to_owned());
        }
        allowed
    }

    pub(super) const fn needs_declarations(&self) -> bool {
        !self.needed.is_empty()
    }

    /// The declarations that the item needs, in the order of their use.
    pub(super) fn declarations(&self, prefixes: &PrefixMap) -> String {
        let mut declarations = String::new();
        for binding in self.needed.iter().filter_map(|label| prefixes.get(label)) {
            declarations.push_str(
                &PrefixSyntax::Sparql
                    .format_declaration(binding.label().as_str(), binding.namespace().as_str()),
            );
            declarations.push('\n');
        }
        declarations
    }

    /// The item got the declarations that it needed.
    pub(super) fn accept_needed(&mut self) {
        self.declared.extend(self.needed.drain(..));
    }

    /// The item was refused, and its declarations with it.
    pub(super) fn drop_needed(&mut self) {
        self.needed.clear();
    }
}
