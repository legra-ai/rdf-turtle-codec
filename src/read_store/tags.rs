//! Recently seen language tags, validated once.

use rdf_structural_model::{LanguageTag, ModelError};

use crate::text_eq::TextEq;

/// The last few distinct language tags, most recent first. A document
/// usually repeats a handful of tags, so each is parsed once instead of at
/// every literal and every lent view.
pub(crate) struct LanguageTags {
    known: [Option<LanguageTag<String>>; Self::KNOWN],
}

impl LanguageTags {
    const KNOWN: usize = 8;

    pub(crate) fn new() -> Self {
        Self {
            known: Default::default(),
        }
    }

    fn position(&self, text: &str) -> Option<usize> {
        self.known
            .iter()
            .position(|tag| tag.as_ref().is_some_and(|tag| tag.as_str().text_eq(text)))
    }

    /// Validate `text` as a language tag, remembering it.
    pub(crate) fn check(&mut self, text: &str) -> Result<(), ModelError> {
        match self.position(text) {
            Some(index) => self.known[..=index].rotate_right(1),
            None => {
                let tag = LanguageTag::try_new(text.to_owned())?;
                self.known.rotate_right(1);
                self.known[0] = Some(tag);
            }
        }
        Ok(())
    }

    /// The tag `text`, which was validated when it was read.
    pub(crate) fn view<'a>(&'a self, text: &'a str) -> LanguageTag<&'a str> {
        match self.position(text) {
            Some(index) => self.known[index].as_ref().expect("a known tag").as_ref(),
            None => LanguageTag::try_new(text).expect("held language tags were checked when read"),
        }
    }
}
