//! IRI parsing and prefixed-name expansion into recycled buffers.

use iri_namespace::{ExpansionError, NameSyntax, PrefixMap};
use iri_rfc3987::Iri;

use crate::read_store::TextPool;

/// What the reader remembers between IRIs: the last two absolute IRIs with
/// distinct authorities, whose scheme and authority a sibling reuses
/// without validating them again, and the most recently expanded prefixes'
/// namespaces.
pub(crate) struct IriMemory {
    anchors: [Option<Iri<String>>; 2],
    /// Recently expanded prefix labels and their absolute namespaces,
    /// replaced in turn.
    namespaces: [Option<(String, Iri<String>)>; Self::NAMESPACES],
    /// The namespace slot used last, and the one a new namespace replaces.
    current: usize,
    victim: usize,
}

impl IriMemory {
    const NAMESPACES: usize = 8;

    pub(crate) fn new() -> Self {
        Self {
            anchors: [None, None],
            namespaces: Default::default(),
            current: 0,
            victim: 0,
        }
    }

    /// Forget remembered namespaces, after a prefix or base changes.
    pub(crate) fn forget(&mut self) {
        self.namespaces = Default::default();
    }

    /// Parse an absolute IRI in `text`'s own buffer; a relative reference
    /// is returned for resolution.
    pub(crate) fn parse(&mut self, text: String) -> Result<Iri<String>, String> {
        let slot = self.anchors.iter().position(|anchor| {
            anchor
                .as_ref()
                .is_some_and(|anchor| text.starts_with(anchor.before_path()))
        });
        match slot {
            Some(slot) => {
                self.anchors[..=slot].rotate_right(1);
                let anchor = self.anchors[0].as_ref().expect("an anchor matched");
                anchor.parse_sibling_owned(text).map_err(|(_, text)| text)
            }
            None => {
                let iri = Iri::parse_owned(text).map_err(|(_, text)| text)?;
                self.anchors.rotate_right(1);
                self.anchors[0] = Some(iri.clone());
                Ok(iri)
            }
        }
    }

    /// Expand the prefixed name `word` (`prefix:local`).
    pub(crate) fn expand(
        &mut self,
        prefixes: &PrefixMap,
        word: &str,
        syntax: NameSyntax,
        pool: &mut TextPool,
    ) -> Result<Iri<String>, ExpansionError> {
        let Some((prefix, local)) = word.split_once(':') else {
            return prefixes.expand_prefixed_name(word, syntax);
        };
        let remembered = |slot: &Option<(String, Iri<String>)>| {
            matches!(slot, Some((label, _)) if label == prefix)
        };
        let slot = if remembered(&self.namespaces[self.current]) {
            Some(self.current)
        } else {
            self.namespaces.iter().position(remembered)
        };
        match slot {
            Some(slot) => self.current = slot,
            None => {
                let namespace = prefixes
                    .get_in(prefix, syntax)
                    .filter(|binding| binding.is_readable_in(syntax))
                    .and_then(|binding| binding.namespace().as_iri())
                    .map(|namespace| namespace.to_owned());
                let Some(namespace) = namespace else {
                    return prefixes.expand_prefixed_name(word, syntax);
                };
                self.current = self.victim;
                self.victim = (self.victim + 1) % Self::NAMESPACES;
                self.namespaces[self.current] = Some((prefix.to_owned(), namespace));
            }
        }
        let (_, namespace) = self.namespaces[self.current]
            .as_ref()
            .expect("a namespace is remembered");
        let grammar = syntax
            .local_grammar()
            .ok_or(ExpansionError::NoPrefixedNames { syntax })?;
        let suffix = grammar.unescape(local)?;
        namespace
            .with_suffix_in(suffix.as_str(), pool.take())
            .map_err(|(_, buffer)| {
                pool.give(buffer);
                ExpansionError::InvalidIri {
                    text: format!("{}{}", namespace.as_str(), suffix.as_str()),
                }
            })
    }
}
