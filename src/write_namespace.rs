//! Recently matched namespaces, so consecutive IRIs in the same namespace
//! skip the prefix map's longest-match search.

use iri_namespace::{Abbreviation, EscapedLocalName, NameSyntax, PrefixMap};

/// One namespace that won a longest-match search and that no other declared
/// namespace extends, so it stays the longest match for any IRI it prefixes.
struct LeafNamespace {
    syntax: NameSyntax,
    namespace: String,
    label: String,
}

/// A prefixed name: label and escaped local part.
pub(super) struct PrefixedName<'a> {
    pub(super) label: &'a str,
    pub(super) local: EscapedLocalName<'a>,
}

/// The outcome of abbreviating one IRI for a Turtle-family syntax.
pub(super) enum Abbreviated<'a> {
    Prefixed(PrefixedName<'a>),
    Full,
}

/// A small most-recently-used set of leaf namespaces. Entries hold reused
/// strings, so a warm cache allocates nothing. Any prefix declaration
/// clears it.
pub(super) struct NamespaceCache {
    entries: [Option<LeafNamespace>; Self::SLOTS],
    next: usize,
}

impl NamespaceCache {
    const SLOTS: usize = 4;

    pub(super) const fn new() -> Self {
        Self {
            entries: [const { None }; Self::SLOTS],
            next: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries = [const { None }; Self::SLOTS];
        self.next = 0;
    }

    /// Abbreviate `iri` exactly as [`PrefixMap::abbreviate_str`] would.
    pub(super) fn abbreviate<'a>(
        &'a mut self,
        prefixes: &'a PrefixMap,
        iri: &'a str,
        syntax: NameSyntax,
    ) -> Abbreviated<'a> {
        let grammar = syntax.local_grammar().expect("Turtle has prefixed names");
        let cached = self.hit(iri, syntax).and_then(|(slot, namespace_len)| {
            let local = grammar.escape(&iri[namespace_len..]).ok()?;
            Some((slot, local))
        });
        if let Some((slot, local)) = cached {
            let entry = self.entries[slot].as_ref().expect("hit slots are filled");
            return Abbreviated::Prefixed(PrefixedName {
                label: &entry.label,
                local,
            });
        }
        match prefixes.abbreviate_str(iri, syntax) {
            Abbreviation::Prefixed { prefix, local } => {
                self.remember(prefixes, prefix.as_str(), syntax);
                Abbreviated::Prefixed(PrefixedName {
                    label: prefix.as_str(),
                    local,
                })
            }
            Abbreviation::Relative(_) | Abbreviation::Full { .. } => Abbreviated::Full,
        }
    }

    /// The slot and namespace length of a cached namespace prefixing `iri`.
    fn hit(&self, iri: &str, syntax: NameSyntax) -> Option<(usize, usize)> {
        self.entries.iter().enumerate().find_map(|(slot, entry)| {
            let entry = entry.as_ref()?;
            (entry.syntax == syntax && iri.starts_with(entry.namespace.as_str()))
                .then_some((slot, entry.namespace.len()))
        })
    }

    fn remember(&mut self, prefixes: &PrefixMap, label: &str, syntax: NameSyntax) {
        let Some(binding) = prefixes.get(label) else {
            return;
        };
        let namespace = binding.namespace().as_str();
        // bounded: the prefix table is capped by `WriterLimits::prefixes`.
        let extended = prefixes.iter().any(|other| {
            let other = other.namespace().as_str();
            other.len() > namespace.len() && other.starts_with(namespace)
        });
        if extended {
            return;
        }
        let slot = &mut self.entries[self.next];
        self.next = (self.next + 1) % Self::SLOTS;
        match slot {
            Some(entry) => {
                entry.syntax = syntax;
                entry.namespace.clear();
                entry.namespace.push_str(namespace);
                entry.label.clear();
                entry.label.push_str(label);
            }
            None => {
                *slot = Some(LeafNamespace {
                    syntax,
                    namespace: namespace.to_owned(),
                    label: label.to_owned(),
                });
            }
        }
    }
}
