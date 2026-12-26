//! Recently matched namespaces, so consecutive IRIs in the same namespace
//! skip the prefix map's longest-match search.

use std::collections::HashSet;

use iri_namespace::{Abbreviation, EscapedLocalName, LocalGrammar, NameSyntax, PrefixMap};

use crate::{text_eq::TextEq, write_clock::Clock, write_prefixes::PrefixUse};

/// One namespace that won a longest-match search and that no other declared
/// namespace extends, so it stays the longest match for any IRI it prefixes.
struct LeafNamespace {
    namespace: String,
    /// The prefix label followed by its `:`, written in one copy.
    head: String,
}

/// ASCII letters, digits, `_` and `-`: local-name bytes that never need an
/// escape (`-` only after the first).
const PLAIN_NAME: [bool; 256] = {
    let mut table = [false; 256];
    let mut byte = 0;
    while byte < 256 {
        table[byte] =
            (byte as u8).is_ascii_alphanumeric() || byte == b'_' as usize || byte == b'-' as usize;
        byte += 1;
    }
    table
};

/// A local part as written: plain name characters need no escaping check.
pub(super) enum LocalPart<'a> {
    Plain(&'a str),
    Escaped(EscapedLocalName<'a>),
}

impl<'a> LocalPart<'a> {
    /// `suffix` as a Turtle local name. Letters, digits and `_`, with `-`
    /// after the first character, form a valid `PN_LOCAL` as they are;
    /// anything else goes through the grammar's escaping.
    #[inline(always)]
    fn of(suffix: &'a str, grammar: LocalGrammar) -> Option<Self> {
        let bytes = suffix.as_bytes();
        let plain = bytes
            .first()
            .is_some_and(|&first| first != b'-' && PLAIN_NAME[usize::from(first)])
            && bytes[1..].iter().all(|&byte| PLAIN_NAME[usize::from(byte)]);
        if plain {
            return Some(Self::Plain(suffix));
        }
        grammar.escape(suffix).ok().map(Self::Escaped)
    }

    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Escaped(local) => local.as_str(),
        }
    }
}

/// A prefixed name: its head (the label and `:`) and written local part.
pub(super) struct PrefixedName<'a> {
    pub(super) head: NameHead<'a>,
    pub(super) local: LocalPart<'a>,
}

/// The text before a prefixed name's local part.
pub(super) enum NameHead<'a> {
    /// A cached label that already ends with `:`.
    Joined(&'a str),
    /// A bare label; the writer appends the `:`.
    Label(&'a str),
}

/// The outcome of abbreviating one IRI for a Turtle-family syntax.
pub(super) enum Abbreviated<'a> {
    Prefixed(PrefixedName<'a>),
    Full,
}

/// An IRI that has no prefixed form under the current bindings.
struct FullIri {
    iri: String,
}

impl FullIri {
    /// Equality that rejects on length and last byte before comparing all.
    #[inline(always)]
    fn is(&self, iri: &str) -> bool {
        self.iri.len() == iri.len()
            && self.iri.as_bytes().last() == iri.as_bytes().last()
            && self.iri.text_eq(iri)
    }
}

impl LeafNamespace {
    /// Whether `iri` starts with this namespace, rejecting on the byte
    /// where the namespace ends before comparing the rest.
    #[inline(always)]
    fn prefixes(&self, iri: &str) -> bool {
        let namespace = self.namespace.as_bytes();
        namespace
            .last()
            .is_none_or(|last| iri.as_bytes().get(namespace.len() - 1) == Some(last))
            && iri.text_starts_with(&self.namespace)
    }
}

/// Small sets of leaf namespaces whose prefix the item may use, and of IRIs
/// written in full (such as `rdf:first` without an `rdf` binding). Entries hold reused strings, so a
/// warm cache allocates nothing. Any prefix declaration clears it.
pub(super) struct NamespaceCache {
    syntax: NameSyntax,
    grammar: LocalGrammar,
    entries: Clock<LeafNamespace, 4>,
    full: Clock<FullIri, 8>,
    /// Per role, the slots of the last namespace and full-IRI hits.
    hints: [(usize, usize); IriRole::COUNT],
    /// The namespaces that others extend, computed when first needed.
    // bounded: some of the bound namespaces.
    extended: Option<HashSet<String>>,
}

/// Where an IRI is written. Each role tends to repeat its own namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum IriRole {
    Subject,
    Predicate,
    Object,
    Datatype,
    Graph,
}

impl IriRole {
    const COUNT: usize = 5;
}

impl NamespaceCache {
    /// A cache for one Turtle-family syntax.
    pub(super) fn new(syntax: NameSyntax) -> Self {
        Self {
            syntax,
            grammar: syntax
                .local_grammar()
                .expect("Turtle-family syntaxes have prefixed names"),
            entries: Clock::new(),
            full: Clock::new(),
            hints: [(0, 0); IriRole::COUNT],
            extended: None,
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new(self.syntax);
    }

    /// Take in that `namespace`, which had no prefix, is now bound: forget only
    /// what that changes.
    pub(super) fn add(&mut self, prefixes: &PrefixMap, namespace: &str) {
        self.entries
            .forget(|entry| namespace.starts_with(&entry.namespace));
        self.full.forget(|full| full.iri.starts_with(namespace));
        let Some(extended) = &mut self.extended else {
            return;
        };
        for binding in prefixes.iter() {
            let other = binding.namespace().as_str();
            if other == namespace {
                continue;
            }
            if namespace.starts_with(other) {
                extended.insert(other.to_owned());
            } else if other.starts_with(namespace) {
                extended.insert(namespace.to_owned());
            }
        }
    }

    /// Abbreviate `iri` exactly as [`PrefixMap::abbreviate_str`] would, if the
    /// item may use that prefix.
    pub(super) fn abbreviate<'a>(
        &'a mut self,
        prefixes: &'a PrefixMap,
        prefix_use: &mut PrefixUse,
        iri: &'a str,
        role: IriRole,
    ) -> Abbreviated<'a> {
        let (namespace_hint, full_hint) = &mut self.hints[role as usize];
        let (syntax, grammar) = (self.syntax, self.grammar);
        let hinted = self
            .entries
            .peek(*namespace_hint)
            .is_some_and(|entry| entry.prefixes(iri));
        let found = if hinted {
            self.entries.touch(*namespace_hint);
            Some(*namespace_hint)
        } else {
            self.entries
                .find(namespace_hint, |entry| entry.prefixes(iri))
        };
        let cached = found.and_then(|slot| {
            let namespace_len = self.entries.get(slot).namespace.len();
            let local = LocalPart::of(&iri[namespace_len..], grammar)?;
            let better = matches!(local, LocalPart::Escaped(_))
                && prefix_use.generates()
                && Self::wants_deeper(prefix_use, iri, namespace_len);
            (!better).then_some((slot, local))
        });
        if let Some((slot, local)) = cached {
            let entry = self.entries.get(slot);
            return Abbreviated::Prefixed(PrefixedName {
                head: NameHead::Joined(&entry.head),
                local,
            });
        }
        if self.full.find(full_hint, |full| full.is(iri)).is_some() {
            return Abbreviated::Full;
        }
        if Self::matches_no_namespace(prefixes, iri) {
            self.want_or_remember(prefix_use, iri);
            return Abbreviated::Full;
        }
        match prefixes.abbreviate_str(iri, syntax) {
            Abbreviation::Prefixed { prefix, .. }
                if prefix_use.generates()
                    && prefixes.get(prefix.as_str()).is_some_and(|binding| {
                        Self::wants_deeper(prefix_use, iri, binding.namespace().as_str().len())
                    }) =>
            {
                Abbreviated::Full
            }
            // Not remembered: a later item may be allowed to use the prefix.
            Abbreviation::Prefixed { prefix, .. } if !prefix_use.allows(prefix.as_str()) => {
                Abbreviated::Full
            }
            Abbreviation::Prefixed { prefix, local } => {
                self.remember(prefixes, prefix.as_str());
                Abbreviated::Prefixed(PrefixedName {
                    head: NameHead::Label(prefix.as_str()),
                    local: LocalPart::Escaped(local),
                })
            }
            Abbreviation::Relative(_) | Abbreviation::Full { .. } => {
                self.want_or_remember(prefix_use, iri);
                Abbreviated::Full
            }
        }
    }

    /// Whether `iri` goes on with a separator after its first `covered` bytes,
    /// and gets a prefix of its own rather than an escaped separator.
    fn wants_deeper(prefix_use: &mut PrefixUse, iri: &str, covered: usize) -> bool {
        iri[covered..].contains(['/', '#']) && prefix_use.want_for(iri, covered)
    }

    /// Ask for a prefix for `iri`, or remember that it is written in full.
    #[inline(always)]
    fn want_or_remember(&mut self, prefix_use: &mut PrefixUse, iri: &str) {
        if !prefix_use.generates() || (!prefix_use.want_for(iri, 0) && prefix_use.is_final()) {
            self.remember_full(iri);
        }
    }

    /// Whether a short prefix table has no namespace that starts `iri`,
    /// checked directly instead of through the prefix map's search.
    fn matches_no_namespace(prefixes: &PrefixMap, iri: &str) -> bool {
        const DIRECT_SCAN: usize = 8;
        // bounded: only tables of at most DIRECT_SCAN bindings are scanned.
        prefixes.len() <= DIRECT_SCAN
            && prefixes
                .iter()
                .all(|binding| !iri.text_starts_with(binding.namespace().as_str()))
    }

    /// The namespaces that start another namespace.
    fn extended_namespaces(prefixes: &PrefixMap) -> HashSet<String> {
        // bounded: one per bound prefix.
        let mut namespaces: Vec<&str> = prefixes
            .iter()
            .map(|binding| binding.namespace().as_str())
            .collect();
        namespaces.sort_unstable();
        namespaces.dedup();
        // In this order, what extends a namespace comes right after it.
        namespaces
            .windows(2)
            .filter(|pair| pair[1].starts_with(pair[0]))
            .map(|pair| pair[0].to_owned())
            .collect()
    }

    fn remember_full(&mut self, iri: &str) {
        match self.full.victim() {
            Some(full) => {
                full.iri.clear();
                full.iri.push_str(iri);
            }
            slot @ None => {
                *slot = Some(FullIri {
                    iri: iri.to_owned(),
                });
            }
        }
    }

    fn remember(&mut self, prefixes: &PrefixMap, label: &str) {
        let Some(binding) = prefixes.get(label) else {
            return;
        };
        let namespace = binding.namespace().as_str();
        let extended = self
            .extended
            .get_or_insert_with(|| Self::extended_namespaces(prefixes));
        if extended.contains(namespace) {
            return;
        }
        match self.entries.victim() {
            Some(entry) => {
                entry.namespace.clear();
                entry.namespace.push_str(namespace);
                entry.head.clear();
                entry.head.push_str(label);
                entry.head.push(':');
            }
            slot @ None => {
                *slot = Some(LeafNamespace {
                    namespace: namespace.to_owned(),
                    head: format!("{label}:"),
                });
            }
        }
    }
}
