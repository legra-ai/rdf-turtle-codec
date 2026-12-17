//! The terms a reader holds while it parses, in recycled slots.
//!
//! Turtle keeps terms alive across items: a subject across its predicate
//! list, a predicate across its object list, the blank node of every open
//! property list or collection. The reader refers to each such term through
//! a [`TermId`]: a handle to a slot of the [`TermStore`] with a holder count.
//! A slot keeps its text buffers when its last holder releases it, and the
//! next term written to it reuses them, so a document is read without
//! allocating once the slots are warm. Items are lent as borrowed views of
//! the slots ([`crate::read_store::view`]).

mod slot;
mod tags;
mod view;

use rdf_structural_model::BaseDirection;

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
        language: bool,
        direction: Option<BaseDirection>,
    },
    /// An RDF 1.2 triple term: subject, predicate, object.
    Triple([TermId; 3]),
}

/// Slots of held terms, reused as terms are released.
///
/// Live terms are bounded by the nesting limit and the few terms of the
/// statement being read, so the store stays small however long the
/// document is.
#[derive(Clone)]
pub(crate) struct TermStore {
    // bounded: grows only to the most terms held at once.
    slots: Vec<Slot>,
    // bounded: indices of `slots`.
    vacant: Vec<u32>,
}

impl TermStore {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            vacant: Vec::new(),
        }
    }

    /// A slot with one holder, for the caller to fill.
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
    pub(crate) fn hold(&mut self, shape: Shape) -> TermId {
        let id = self.vacant();
        self.slot_mut(&id).shape = shape;
        id
    }

    pub(crate) fn builtin(&mut self, builtin: BuiltinIri) -> TermId {
        self.hold(Shape::Builtin(builtin))
    }

    /// Add a holder of `id`'s term.
    pub(crate) fn share(&mut self, id: &TermId) -> TermId {
        self.slots[id.0 as usize].holders += 1;
        TermId(id.0)
    }

    /// Remove a holder; the last one vacates the slot, keeping its buffers.
    pub(crate) fn release(&mut self, id: TermId) {
        let slot = &mut self.slots[id.0 as usize];
        slot.holders -= 1;
        if slot.holders > 0 {
            return;
        }
        let shape = std::mem::replace(&mut slot.shape, Shape::Blank);
        self.vacant.push(id.0);
        if let Shape::Triple(parts) = shape {
            for part in parts {
                self.release(part);
            }
        }
    }

    pub(crate) fn get(&self, id: &TermId) -> &Slot {
        &self.slots[id.0 as usize]
    }

    pub(crate) fn slot_mut(&mut self, id: &TermId) -> &mut Slot {
        &mut self.slots[id.0 as usize]
    }

    /// The triple term's parts, if `id` holds one.
    pub(crate) fn triple_parts(&self, id: &TermId) -> Option<&[TermId; 3]> {
        match &self.get(id).shape {
            Shape::Triple(parts) => Some(parts),
            _ => None,
        }
    }
}
