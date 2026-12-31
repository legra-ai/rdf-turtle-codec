//! One held term and the buffers it keeps for the next.

use iri_rfc3987::Iri;
use rdf_structural_model::BlankNodeLabel;

use super::{Datatype, Shape, interned::Interned};
use crate::read_vocabulary::BuiltinIri;

/// A held term's shape and text. The buffers stay with the slot when its
/// term is released and are refilled by the next term held in it.
#[derive(Clone)]
pub(crate) struct Slot {
    pub(super) holders: u32,
    pub(crate) shape: Shape,
    /// The term's IRI, or a literal's custom datatype, when it is not
    /// interned.
    iri: Option<Iri<String>>,
    /// The table entry of an interned IRI.
    pub(super) interned: Option<Interned>,
    /// The IRI buffer while no IRI is held.
    spare: String,
    /// A blank-node label or a literal's lexical form.
    text: String,
    /// A literal's language tag.
    tag: String,
}

impl Slot {
    /// The longest text whose buffer a slot keeps without a use for it.
    pub(super) const SPARE_BYTES: usize = 1024;

    pub(super) fn new() -> Self {
        Self {
            holders: 1,
            shape: Shape::Builtin(BuiltinIri::Type),
            iri: None,
            interned: None,
            spare: String::new(),
            text: String::new(),
            tag: String::new(),
        }
    }

    #[inline]
    pub(super) fn occupy(&mut self) {
        self.holders = 1;
    }

    /// Forget the term, whoever held it, keeping the buffers.
    pub(super) fn vacate(&mut self) {
        self.holders = 0;
        self.shape = Shape::Builtin(BuiltinIri::Type);
        self.interned = None;
        self.spare = self.iri_buffer();
        self.text.clear();
        self.tag.clear();
        self.shed();
    }

    /// Drop the buffers that a long text made large and that the term, if
    /// there is one, does not use.
    pub(super) fn shed(&mut self) {
        let held = self.holders > 0;
        let (iri, text, tag) = match self.shape {
            _ if !held => (false, false, false),
            Shape::Iri => (true, false, false),
            Shape::Blank => (false, true, false),
            Shape::Literal {
                datatype, language, ..
            } => (matches!(datatype, Datatype::Custom), true, language),
            Shape::Builtin(_) | Shape::Triple(_) => (false, false, false),
        };
        let is_long = |iri: &Iri<String>| iri.capacity() > Self::SPARE_BYTES;
        if (!iri || self.interned.is_some()) && self.iri.as_ref().is_some_and(is_long) {
            self.iri = None;
        }
        for (buffer, used) in [
            (&mut self.spare, false),
            (&mut self.text, text),
            (&mut self.tag, tag),
        ] {
            if !used && buffer.capacity() > Self::SPARE_BYTES {
                *buffer = String::new();
            }
        }
    }

    /// Bytes the slot's buffers take.
    pub(super) fn text_capacity(&self) -> usize {
        let iri = self.iri.as_ref().map_or(0, |iri| iri.as_str().len());
        iri + self.spare.capacity() + self.text.capacity() + self.tag.capacity()
    }

    /// The IRI buffer, emptied, for an IRI to be written into.
    #[inline]
    pub(crate) fn iri_buffer(&mut self) -> String {
        let mut buffer = match self.iri.take() {
            Some(iri) => iri.into_string(),
            None => std::mem::take(&mut self.spare),
        };
        buffer.clear();
        buffer
    }

    /// Hold `iri`, written into the slot's buffer.
    #[inline]
    pub(crate) fn set_iri(&mut self, iri: Iri<String>) {
        self.iri = Some(iri);
    }

    /// Return the buffer of an IRI that was not held.
    #[inline]
    pub(crate) fn restore_buffer(&mut self, buffer: String) {
        self.spare = buffer;
    }

    /// Refer to an interned IRI, pinned for this slot.
    #[inline]
    pub(crate) fn set_interned(&mut self, interned: Interned) {
        self.interned = Some(interned);
    }

    /// The slot's own IRI.
    #[inline]
    pub(super) fn own_iri(&self) -> &Iri<String> {
        self.iri.as_ref().expect("the slot holds an IRI")
    }

    #[inline]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// The text buffer, emptied.
    #[inline]
    pub(crate) fn text_mut(&mut self) -> &mut String {
        self.text.clear();
        &mut self.text
    }

    #[inline]
    pub(crate) fn tag(&self) -> &str {
        &self.tag
    }

    #[inline]
    pub(crate) fn set_tag(&mut self, tag: &str) {
        self.tag.clear();
        self.tag.push_str(tag);
    }

    /// Write the label of the anonymous blank node numbered `index`.
    pub(crate) fn set_anonymous(&mut self, index: u64) {
        BlankNodeLabel::Anonymous(index).push_onto(self.text_mut());
        self.shape = Shape::Blank;
    }

    /// Hold the blank node that the document labels `label`.
    #[inline]
    pub(crate) fn set_labelled(&mut self, label: &str) {
        if BlankNodeLabel::is_reserved(label) {
            self.set_reserved(label);
        } else {
            self.text_mut().push_str(label);
        }
        self.shape = Shape::Blank;
    }

    /// Kept apart, so that the other labels do not pay for it.
    #[cold]
    #[inline(never)]
    fn set_reserved(&mut self, label: &str) {
        BlankNodeLabel::Document(label).push_onto(self.text_mut());
    }
}
