//! Which of the writer's prefixes the document declares.

use std::collections::BTreeSet;

use iri_namespace::{IriSplit, PrefixBinding, PrefixMap, PrefixNamer, PrefixSyntax};
use iri_rfc3987::Iri;

/// Follows the use of prefixes: a document declares a known one just before
/// the first item that needs it.
pub(super) struct PrefixUse {
    // bounded: `limit`.
    declared: BTreeSet<String>,
    /// Those that the item being encoded needs first.
    // bounded: with `declared`, `limit`.
    needed: Vec<String>,
    /// Whether the item being encoded needs any, or asks for new ones.
    pending: bool,
    limit: usize,
    /// Whether a declaration can go before the item being encoded.
    can_declare: bool,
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
            declared: BTreeSet::new(),
            needed: Vec::new(),
            pending: false,
            limit,
            can_declare: true,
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
    pub(super) fn want_for(&mut self, iri: &str, covered: usize) -> bool {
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
            (namespace.len() > covered)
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

    /// Whether an IRI that got no prefix now gets none later either, while the
    /// bindings stay.
    pub(super) const fn is_final(&self) -> bool {
        self.can_declare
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
        self.declared.contains(label)
            || self.declared.len() + self.needed.len() + wanted < self.limit
    }

    /// Record a declaration that the document has.
    pub(super) fn declare(&mut self, label: &str) {
        self.declared.insert(label.to_owned());
    }

    pub(super) fn is_declared(&self, label: &str) -> bool {
        self.declared.contains(label)
    }

    /// The declarations of the document, the shorter prefixes first.
    pub(super) fn declared_in(&self, prefixes: &PrefixMap) -> PrefixMap {
        // bounded: `limit`.
        let mut bindings: Vec<_> = self
            .declared
            .iter()
            .filter_map(|label| prefixes.get(label))
            .collect();
        bindings.sort_unstable_by(|a, b| a.label().block_order(b.label()));
        let mut declared = PrefixMap::default();
        for binding in bindings {
            declared
                .declare_binding(binding.clone())
                .expect("each prefix is declared once");
        }
        declared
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
        self.declared.extend(self.needed.drain(..));
    }

    /// The item was refused, and its declarations with it.
    pub(super) fn drop_needed(&mut self) {
        self.pending = false;
        self.needed.clear();
        if let Some(generated) = &mut self.generated {
            generated.wanted.clear();
        }
    }
}
