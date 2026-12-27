//! [`FullIri`] — an IRI between `<` and `>`.

use rdf_canonical_form::InvisibleCharacters;

/// Writes an IRI in full, with its invisible characters as codes.
#[derive(Debug, Clone, Copy)]
pub(super) struct FullIri<'t>(&'t str);

impl<'t> FullIri<'t> {
    pub(super) const fn new(iri: &'t str) -> Self {
        Self(iri)
    }

    /// `iri`, if it has an invisible character. A prefixed name has no codes,
    /// so such an IRI is always written in full.
    pub(super) fn needed_for(iri: &'t str) -> Option<Self> {
        // An IRI has no ASCII controls, and nearly all are ASCII.
        let is_needed = !iri.is_ascii() && InvisibleCharacters::first_in(iri).is_some();
        is_needed.then_some(Self(iri))
    }

    pub(super) fn text(self) -> String {
        let mut text = String::with_capacity(self.0.len() + "<>".len());
        text.push('<');
        let mut rest = self.0;
        while let Some((at, character)) = InvisibleCharacters::first_in(rest) {
            text.push_str(&rest[..at]);
            text.push_str(&character.to_string());
            rest = &rest[at + character.get().len_utf8()..];
        }
        text.push_str(rest);
        text.push('>');
        text
    }
}
