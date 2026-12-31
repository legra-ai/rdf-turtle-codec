//! The terms a reader holds while it parses, in recycled slots.
//!
//! Turtle keeps terms alive across items: a subject across its predicate
//! list, a predicate across its object list, the blank node of every open
//! property list or collection. The reader refers to each such term through
//! a [`TermId`]: a handle to a slot of the [`TermStore`] with a holder count.
//! A slot keeps its text buffers when its last holder releases it, and the next
//! term written to it reuses them, so a document is read without allocating once
//! the slots are warm. Long buffers are dropped from time to time. Items are
//! lent as borrowed views of the slots ([`crate::read_store::view`]).

mod interned;
mod slot;
mod tags;
mod view;

use rdf_structural_model::{BaseDirection, BlankNodeLabel, BlankNodeOrigin, DatatypeOrigin};

pub(crate) use interned::IriTable;
use interned::Pins;
use iri_rfc3987::Iri;
pub(crate) use slot::Slot;
pub(crate) use tags::LanguageTags;
pub(crate) use view::ViewContext;

use crate::read_vocabulary::BuiltinIri;

/// One holder of a term in the [`TermStore`]. [`TermStore::share`] adds a
/// holder and [`TermStore::release`] removes one. Cloning copies the handle
/// without adding a holder; only a parser checkpoint does that, together
/// with the store it refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TermId(u32);

/// The datatype of a held literal.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Datatype {
    Builtin(BuiltinIri),
    /// The slot's IRI.
    Custom,
}

/// What a slot holds; its text lies in the slot's buffers.
#[derive(Clone, Debug)]
pub(crate) enum Shape {
    /// The slot's IRI.
    Iri,
    Builtin(BuiltinIri),
    /// The slot's text is the label, without `_:`.
    Blank,
    /// The slot's text is the lexical form; with a language, its tag is
    /// the slot's tag.
    Literal {
        datatype: Datatype,
        /// Whether the document wrote the datatype.
        origin: DatatypeOrigin,
        language: bool,
        direction: Option<BaseDirection>,
    },
    /// An RDF 1.2 triple term: subject, predicate, object.
    Triple([TermId; 3]),
}

/// Slots of held terms, reused as terms are released.
///
/// Live terms are bounded by the open nested structures, up to the nesting
/// limits, and the few terms of the statement being read, so the store stays
/// small however long the document is.
pub(crate) struct TermStore {
    // bounded: grows only to the most terms held at once.
    slots: Vec<Slot>,
    // bounded: indices of `slots`.
    vacant: Vec<u32>,
    pub(crate) table: IriTable,
    /// The bytes of the long texts written since the slots were last looked
    /// through for long buffers without a use.
    long_bytes: usize,
}

/// What a step that may be undone can change of a [`TermStore`].
pub(crate) struct StoreCheckpoint {
    /// Copies of the terms the step can reach.
    // bounded: the terms of the few structures one step can close.
    reachable: Vec<(u32, Slot)>,
    /// How many slots there were.
    slots: usize,
    // bounded: indices of the store's slots.
    vacant: Vec<u32>,
    pins: Pins,
}

impl TermStore {
    /// Save what a step may change before it runs. The step may share and
    /// release only the terms in `reachable`, their parts, and terms it
    /// makes. The interned table keeps its entries until
    /// [`TermStore::restore`] or [`TermStore::commit`].
    pub(crate) fn checkpoint<'a>(
        &mut self,
        reachable: impl Iterator<Item = &'a TermId>,
    ) -> StoreCheckpoint {
        self.table.freeze(true);
        let mut saved = Vec::new();
        for id in reachable {
            self.save(id, &mut saved);
        }
        StoreCheckpoint {
            reachable: saved,
            slots: self.slots.len(),
            vacant: self.vacant.clone(),
            pins: self.table.pins(),
        }
    }

    /// Copy `id`'s slot and those of a triple term's parts.
    fn save(&self, id: &TermId, saved: &mut Vec<(u32, Slot)>) {
        let slot = self.get(id);
        if let Shape::Triple(parts) = &slot.shape {
            for part in parts {
                self.save(part, saved);
            }
        }
        saved.push((id.0, slot.clone()));
    }

    /// Undo a step.
    pub(crate) fn restore(&mut self, checkpoint: StoreCheckpoint) {
        self.slots.truncate(checkpoint.slots);
        for (at, &index) in checkpoint.vacant.iter().enumerate() {
            // The same entry in the same place is vacant now, too.
            if self.vacant.get(at) != Some(&index) {
                self.slots[index as usize].vacate();
            }
        }
        for (index, slot) in checkpoint.reachable {
            self.slots[index as usize] = slot;
        }
        self.vacant = checkpoint.vacant;
        self.table.restore_pins(&checkpoint.pins);
        self.table.freeze(false);
    }

    /// Keep a step that may have been undone.
    pub(crate) fn commit(&mut self) {
        self.table.freeze(false);
    }

    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            vacant: Vec::new(),
            table: IriTable::new(),
            long_bytes: 0,
        }
    }

    /// Note that a slot gets a text of `bytes`. A document without long texts
    /// pays one comparison for each.
    #[inline]
    pub(crate) fn note(&mut self, bytes: usize) {
        if bytes > Slot::SPARE_BYTES {
            self.long_bytes = self.long_bytes.saturating_add(bytes);
        }
    }

    /// Drop the long buffers that no term uses, if [`Self::LONG_BYTES`] of long
    /// texts were written since the last time. Only between terms: a term that
    /// is half written has no shape yet.
    #[inline]
    pub(crate) fn tidy(&mut self) {
        if self.long_bytes > Self::LONG_BYTES {
            self.shed();
        }
    }

    #[cold]
    #[inline(never)]
    fn shed(&mut self) {
        self.long_bytes = 0;
        for slot in &mut self.slots {
            slot.shed();
        }
    }

    /// The long texts to write before the slots are looked through.
    const LONG_BYTES: usize = 1 << 20;

    /// Term text worth keeping for another document.
    const KEPT_TEXT_BYTES: usize = 16 * 1024;
    /// Slots worth keeping for another document.
    const KEPT_SLOTS: usize = 64;

    /// This store without any term, keeping its buffers unless a document
    /// made them large.
    pub(crate) fn emptied(mut self) -> Self {
        let text = self.slots.iter().map(Slot::text_capacity).sum::<usize>();
        if text + self.table.text_capacity() > Self::KEPT_TEXT_BYTES
            || self.slots.len() > Self::KEPT_SLOTS
        {
            return Self::new();
        }
        for slot in &mut self.slots {
            slot.vacate();
        }
        self.vacant.clear();
        self.vacant.extend(0..self.slots.len() as u32);
        self.table.clear();
        self.long_bytes = 0;
        self
    }

    /// A slot with one holder, for the caller to fill.
    #[inline]
    pub(crate) fn vacant(&mut self) -> TermId {
        match self.vacant.pop() {
            Some(index) => {
                self.slots[index as usize].occupy();
                TermId(index)
            }
            None => {
                let index = u32::try_from(self.slots.len()).expect("held terms are bounded");
                self.slots.push(Slot::new());
                TermId(index)
            }
        }
    }

    /// Hold a term of `shape` that has no text.
    #[inline]
    pub(crate) fn hold(&mut self, shape: Shape) -> TermId {
        let id = self.vacant();
        self.slot_mut(&id).shape = shape;
        id
    }

    #[inline]
    pub(crate) fn builtin(&mut self, builtin: BuiltinIri) -> TermId {
        self.hold(Shape::Builtin(builtin))
    }

    /// Add a holder of `id`'s term.
    #[inline]
    pub(crate) fn share(&mut self, id: &TermId) -> TermId {
        self.slots[id.0 as usize].holders += 1;
        TermId(id.0)
    }

    /// Remove a holder; the last one vacates the slot, keeping its buffers.
    /// [`TermStore::tidy`] drops the long ones later.
    #[inline]
    pub(crate) fn release(&mut self, id: TermId) {
        let slot = &mut self.slots[id.0 as usize];
        slot.holders -= 1;
        if slot.holders > 0 {
            return;
        }
        if let Some(interned) = slot.interned.take() {
            self.table.unpin(interned);
        }
        self.vacant.push(id.0);
        if let Shape::Triple(_) = slot.shape {
            self.release_parts(id);
        }
    }

    /// Release a vacated triple term's parts.
    #[inline(never)]
    fn release_parts(&mut self, id: TermId) {
        let shape = std::mem::replace(&mut self.slots[id.0 as usize].shape, Shape::Blank);
        if let Shape::Triple(parts) = shape {
            for part in parts {
                self.release(part);
            }
        }
    }

    /// The bytes of the text that `id` holds; 0 for a built-in IRI and for a
    /// label that the document did not write.
    pub(crate) fn text_bytes(&self, id: &TermId) -> usize {
        let slot = self.get(id);
        match &slot.shape {
            Shape::Builtin(_) => 0,
            Shape::Iri => self.iri_of(slot).as_str().len(),
            Shape::Blank => match BlankNodeLabel::origin(slot.text()) {
                BlankNodeOrigin::Anonymous => 0,
                BlankNodeOrigin::Labelled => slot.text().len(),
            },
            Shape::Literal {
                datatype, language, ..
            } => {
                let datatype = match datatype {
                    Datatype::Builtin(_) => 0,
                    Datatype::Custom => self.iri_of(slot).as_str().len(),
                };
                let tag = if *language { slot.tag().len() } else { 0 };
                slot.text().len() + datatype + tag
            }
            // As deep as triple terms may nest.
            Shape::Triple(parts) => parts.iter().map(|part| self.text_bytes(part)).sum(),
        }
    }

    /// The IRI `slot` holds or refers to.
    pub(crate) fn iri_of<'a>(&'a self, slot: &'a Slot) -> &'a Iri<String> {
        match slot.interned {
            Some(interned) => self.table.get(interned),
            None => slot.own_iri(),
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: &TermId) -> &Slot {
        &self.slots[id.0 as usize]
    }

    #[inline]
    pub(crate) fn slot_mut(&mut self, id: &TermId) -> &mut Slot {
        &mut self.slots[id.0 as usize]
    }

    /// How the literal that `id` holds, or that is the object of its innermost
    /// triple term, got its datatype. `None` without a literal.
    pub(crate) fn datatype_origin(&self, id: &TermId) -> Option<DatatypeOrigin> {
        let mut id = id;
        loop {
            match &self.get(id).shape {
                Shape::Literal { origin, .. } => return Some(*origin),
                Shape::Triple([_, _, object]) => id = object,
                Shape::Iri | Shape::Builtin(_) | Shape::Blank => return None,
            }
        }
    }

    /// The triple term's parts, if `id` holds one.
    #[inline]
    pub(crate) fn triple_parts(&self, id: &TermId) -> Option<&[TermId; 3]> {
        match &self.get(id).shape {
            Shape::Triple(parts) => Some(parts),
            _ => None,
        }
    }
}
