//! IRI parsing and prefixed-name expansion into recycled buffers.

use iri_namespace::{ExpansionError, NameSyntax, PrefixMap};
use iri_rfc3987::Iri;

use crate::text_eq::TextEq;

/// What the reader remembers between IRIs: the last two absolute IRIs with
/// distinct authorities, whose scheme and authority a sibling reuses
/// without validating them again, and the most recently expanded prefixes'
/// namespaces.
#[derive(Clone)]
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
    /// From this length on an expanded name takes no more room than it needs.
    const EXACT: usize = 1024;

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

    /// Expand `prefix:local` into `buffer`. `local` is a valid local name,
    /// checked when it was scanned; `escaped` says whether it holds escapes
    /// to remove first. Only the appended suffix is validated as part of
    /// the IRI. A result of more than `most` bytes is an error.
    pub(crate) fn expand(
        &mut self,
        prefixes: &PrefixMap,
        name: PrefixedName<'_>,
        syntax: NameSyntax,
        mut buffer: String,
        most: usize,
    ) -> Result<Iri<String>, (NameError, String)> {
        let Some(slot) = self.namespace(prefixes, name.prefix, syntax) else {
            let error = prefixes
                .expand(name.prefix, name.local, syntax)
                .err()
                .unwrap_or(ExpansionError::UnknownPrefix {
                    prefix: name.prefix.to_owned(),
                });
            return Err((error.into(), buffer));
        };
        let (_, namespace) = self.namespaces[slot]
            .as_ref()
            .expect("a namespace is remembered");
        let unescaped;
        let suffix = if name.escaped {
            let grammar = syntax
                .local_grammar()
                .expect("the reader's syntaxes have prefixed names");
            unescaped = match grammar.unescape(name.local) {
                Ok(suffix) => suffix,
                Err(error) => return Err((ExpansionError::from(error).into(), buffer)),
            };
            unescaped.as_str()
        } else {
            name.local
        };
        let length = namespace.as_str().len() + suffix.len();
        if length > most {
            return Err((NameError::Length, buffer));
        }
        if length > Self::EXACT {
            buffer.clear();
            buffer.reserve_exact(length);
        }
        namespace
            .with_suffix_in(suffix, buffer)
            .map_err(|(_, buffer)| {
                let error = ExpansionError::InvalidIri {
                    text: format!("{}{}", namespace.as_str(), suffix),
                };
                (error.into(), buffer)
            })
    }

    /// The remembered slot of `prefix`'s absolute namespace, remembering it
    /// now if needed; `None` when it has none readable in `syntax`.
    fn namespace(
        &mut self,
        prefixes: &PrefixMap,
        prefix: &str,
        syntax: NameSyntax,
    ) -> Option<usize> {
        let remembered = |slot: &Option<(String, Iri<String>)>| matches!(slot, Some((label, _)) if label.text_eq(prefix));
        if remembered(&self.namespaces[self.current]) {
            return Some(self.current);
        }
        if let Some(slot) = self.namespaces.iter().position(remembered) {
            self.current = slot;
            return Some(slot);
        }
        let namespace = prefixes
            .get_in(prefix, syntax)
            .filter(|binding| binding.is_readable_in(syntax))
            .and_then(|binding| binding.namespace().as_iri())
            .map(|namespace| namespace.to_owned())?;
        self.current = self.victim;
        self.victim = (self.victim + 1) % Self::NAMESPACES;
        self.namespaces[self.current] = Some((prefix.to_owned(), namespace));
        Some(self.current)
    }
}

/// Why a prefixed name has no IRI.
pub(crate) enum NameError {
    Expansion(ExpansionError),
    /// It has more bytes than allowed.
    Length,
}

impl From<ExpansionError> for NameError {
    fn from(error: ExpansionError) -> Self {
        Self::Expansion(error)
    }
}

/// A scanned prefixed name, split at its colon.
pub(crate) struct PrefixedName<'a> {
    pub(crate) prefix: &'a str,
    pub(crate) local: &'a str,
    pub(crate) escaped: bool,
}
