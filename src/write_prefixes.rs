//! Which of the writer's prefixes the document declares.

use std::collections::BTreeMap;

use iri_namespace::{
    IriSplit, PrefixAdmission, PrefixBinding, PrefixCandidate, PrefixMap, PrefixNamer, PrefixSyntax,
};
use iri_rfc3987::Iri;

/// The longest namespace, in bytes, for which a writer makes up a prefix.
///
/// The writer holds every declared namespace until the document ends, and one
/// can be as long as its IRI. Without a limit, a few hundred long IRIs in the
/// data could fill the memory. A longer namespace is of no use as a prefix
/// either: its IRIs are written in full. Prefixes that the caller gives have no
/// such limit.
pub const MAX_GENERATED_NAMESPACE_BYTES: usize = 2048;

/// Where a prefix is declared.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Declared {
    /// In this text, as the one with this number.
    Here(usize),
    /// In another piece of the document.
    Elsewhere,
}

/// Whether a text with a deferred header has a term that RDF 1.1 does not have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rdf12Use {
    None,
    /// Only the item being encoded, which can still be refused.
    Item,
    Text,
}

/// Follows the use of prefixes: a document declares a known one just before
/// the first item that needs it, or all of them in a header.
pub(super) struct PrefixUse {
    // bounded: `limit`.
    declared: BTreeMap<String, Declared>,
    /// Those that the item being encoded needs first.
    // bounded: with `declared`, `limit`.
    needed: Vec<String>,
    /// Whether the item being encoded needs any, or asks for new ones, or is
    /// the first one for which a header announces the version.
    pending: bool,
    limit: usize,
    /// Whether a declaration can go before the item being encoded.
    can_declare: bool,
    /// Whether a header has the declarations, so that they go before no item.
    deferred: bool,
    /// Followed only for a header.
    rdf12: Rdf12Use,
    generated: Option<GeneratedPrefixes>,
}

/// Prefixes for namespaces that have none.
struct GeneratedPrefixes {
    namer: PrefixNamer,
    /// How many more may be generated.
    left: usize,
    /// The namespaces that the item being encoded asks a prefix for.
    // bounded: `left`.
    wanted: Vec<Iri<String>>,
}

impl PrefixUse {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            declared: BTreeMap::new(),
            needed: Vec::new(),
            pending: false,
            limit,
            can_declare: true,
            deferred: false,
            rdf12: Rdf12Use::None,
            generated: None,
        }
    }

    /// Generate at most `limit` prefixes, none of them a label in `prefixes`.
    pub(super) fn generate(&mut self, limit: usize, prefixes: &PrefixMap) {
        let labels = prefixes.iter().map(|binding| binding.label().as_str());
        self.generated = Some(GeneratedPrefixes {
            namer: PrefixNamer::new(labels),
            left: limit,
            wanted: Vec::new(),
        });
    }

    pub(super) const fn generates(&self) -> bool {
        self.generated.is_some()
    }

    /// Never generate `label`.
    pub(super) fn reserve(&mut self, label: &str) {
        if let Some(generated) = &mut self.generated {
            generated.namer.reserve(label);
        }
    }

    /// Ask for a prefix for `iri`. The best one so far stands for the first
    /// `covered` bytes, or for none. Whether the item gets a better one: it is
    /// then encoded again.
    fn want_for(&mut self, iri: &str, covered: usize) -> bool {
        let used = self.declared.len() + self.needed.len();
        let Some(generated) = &mut self.generated else {
            return false;
        };
        if !self.can_declare
            || generated.wanted.len() >= generated.left
            || used + generated.wanted.len() >= self.limit
        {
            return false;
        }
        let Some(namespace) = Iri::parse(iri).ok().and_then(|iri| {
            let split = IriSplit::of(&iri).ok()?;
            let namespace = split.namespace();
            (covered < namespace.len() && namespace.len() <= MAX_GENERATED_NAMESPACE_BYTES)
                .then(|| Iri::parse_owned(namespace.to_owned()).ok())
                .flatten()
        }) else {
            return false;
        };
        if !generated.wanted.contains(&namespace) {
            generated.wanted.push(namespace);
        }
        self.pending = true;
        true
    }

    /// Name the namespaces that the item asked a prefix for, and count those
    /// prefixes among the ones that it needs first. The item can then ask for
    /// no others.
    pub(super) fn name_wanted(&mut self) -> Vec<PrefixBinding> {
        let Some(generated) = &mut self.generated else {
            return Vec::new();
        };
        if generated.wanted.is_empty() {
            return Vec::new();
        }
        self.can_declare = false;
        generated.left -= generated.wanted.len();
        // bounded: the prefix limit.
        let mut bindings = Vec::with_capacity(generated.wanted.len());
        for namespace in generated.wanted.drain(..) {
            let label = generated.namer.name(&namespace);
            self.needed.push(label.as_str().to_owned());
            bindings.push(PrefixBinding::new(label, namespace));
        }
        bindings
    }

    /// Whether the document may declare `label` within the limit.
    pub(super) fn has_room_for(&self, label: &str) -> bool {
        let wanted = match &self.generated {
            Some(generated) => generated.wanted.len(),
            None => 0,
        };
        self.declared.contains_key(label)
            || self.declared.len() + self.needed.len() + wanted < self.limit
    }

    /// Record a declaration that the document has.
    pub(super) fn declare(&mut self, label: &str) {
        self.declare_owned(label.to_owned());
    }

    fn declare_owned(&mut self, label: String) {
        let number = self.declared.len();
        self.declared.entry(label).or_insert(Declared::Here(number));
    }

    /// Record a declaration that another piece of the document has.
    pub(super) fn declare_elsewhere(&mut self, label: &str) {
        self.declared.insert(label.to_owned(), Declared::Elsewhere);
    }

    /// Leave all declarations to a header.
    pub(super) const fn defer(&mut self) {
        self.deferred = true;
    }

    pub(super) const fn is_deferred(&self) -> bool {
        self.deferred
    }

    /// The item being encoded has a term that RDF 1.1 does not have.
    pub(super) const fn note_rdf12(&mut self) {
        if self.deferred && matches!(self.rdf12, Rdf12Use::None) {
            self.rdf12 = Rdf12Use::Item;
            self.pending = true;
        }
    }

    pub(super) const fn uses_rdf12(&self) -> bool {
        matches!(self.rdf12, Rdf12Use::Text)
    }

    pub(super) fn is_declared(&self, label: &str) -> bool {
        self.declared.contains_key(label)
    }

    /// The declarations of the document, the shorter prefixes first.
    pub(super) fn declared_in(&self, prefixes: &PrefixMap) -> PrefixMap {
        // bounded: `limit`.
        let mut bindings: Vec<_> = self
            .declared
            .keys()
            .filter_map(|label| prefixes.get(label))
            .collect();
        bindings.sort_unstable_by(|a, b| a.label().block_order(b.label()));
        Self::map_of(bindings)
    }

    /// The declarations of this text, in the order of their first use.
    pub(super) fn declared_here(&self, prefixes: &PrefixMap) -> PrefixMap {
        // bounded: `limit`.
        let mut bindings: Vec<_> = self
            .declared
            .iter()
            .filter(|(_, declared)| **declared != Declared::Elsewhere)
            .filter_map(|(label, declared)| Some((declared, prefixes.get(label)?)))
            .collect();
        bindings.sort_unstable_by_key(|(declared, _)| **declared);
        Self::map_of(bindings.into_iter().map(|(_, binding)| binding))
    }

    fn map_of<'a>(bindings: impl IntoIterator<Item = &'a PrefixBinding>) -> PrefixMap {
        let mut declared = PrefixMap::default();
        for binding in bindings {
            declared
                .declare_binding(binding.clone())
                .expect("each prefix is declared once");
        }
        declared
    }

    /// Start an item. Inside `[ … ]` no declaration can go before it, so there
    /// `can_declare` is false. A header can take one at any time.
    #[inline(always)]
    pub(super) fn start_item(&mut self, can_declare: bool) {
        self.can_declare = can_declare || self.deferred;
    }

    /// Whether the item may use `label`. If the document does not declare it
    /// yet, the item needs that first.
    fn allows(&mut self, label: &str) -> bool {
        if self.declared.contains_key(label) || self.needed.iter().any(|needed| needed == label) {
            return true;
        }
        let allowed = self.can_declare && self.has_room_for(label);
        if allowed {
            self.pending = true;
            self.needed.push(label.to_owned());
        }
        allowed
    }

    pub(super) const fn needs_declarations(&self) -> bool {
        self.pending
    }

    /// The declarations that the item needs, in the order of their use.
    pub(super) fn declarations(&self, prefixes: &PrefixMap) -> String {
        let mut declarations = String::new();
        for binding in self.needed.iter().filter_map(|label| prefixes.get(label)) {
            Self::push_declaration(&mut declarations, binding);
        }
        declarations
    }

    pub(super) fn push_declaration(declarations: &mut String, binding: &PrefixBinding) {
        declarations.push_str(
            &PrefixSyntax::Sparql
                .format_declaration(binding.label().as_str(), binding.namespace().as_str()),
        );
        declarations.push('\n');
    }

    /// The item got the declarations that it needed.
    pub(super) fn accept_needed(&mut self) {
        self.pending = false;
        if self.rdf12 == Rdf12Use::Item {
            self.rdf12 = Rdf12Use::Text;
        }
        for label in std::mem::take(&mut self.needed) {
            self.declare_owned(label);
        }
    }

    /// The item was refused, and its declarations with it.
    pub(super) fn drop_needed(&mut self) {
        self.pending = false;
        if self.rdf12 == Rdf12Use::Item {
            self.rdf12 = Rdf12Use::None;
        }
        self.needed.clear();
        if let Some(generated) = &mut self.generated {
            generated.wanted.clear();
        }
    }
}

impl PrefixAdmission for PrefixUse {
    /// An IRI that goes on with a separator after the namespace gets a prefix
    /// of its own, if there can be one, rather than an escaped separator.
    fn admits(&mut self, candidate: PrefixCandidate<'_>) -> bool {
        let deeper = self.generates()
            && candidate.suffix().contains(['/', '#'])
            && self.want_for(candidate.iri(), candidate.namespace().len());
        !deeper && self.allows(candidate.prefix())
    }

    /// Unless it asks for a prefix, or cannot ask now but can later.
    fn stays_full(&mut self, iri: &str) -> bool {
        !self.generates() || (!self.want_for(iri, 0) && self.can_declare)
    }
}
