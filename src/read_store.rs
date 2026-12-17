//! The terms a reader holds while it parses, in recycled buffers.
//!
//! Turtle keeps terms alive across items: a subject across its predicate
//! list, a predicate across its object list, the blank node of every open
//! property list or collection. The reader refers to each such term through
//! a [`TermId`]: a handle to a slot of the [`TermStore`] with a holder count.
//! When the last holder releases it, the slot's text buffers return to the
//! [`TextPool`] that the lexer fills tokens from, so a document is read
//! without allocating once the buffers are warm. Items are lent as borrowed
//! views of the slots ([`crate::read_store::view`]).

mod pool;
mod tags;
mod view;

use iri_rfc3987::Iri;
use rdf_structural_model::BaseDirection;

pub(crate) use pool::TextPool;
pub(crate) use tags::LanguageTags;
pub(crate) use view::ViewContext;

use crate::read_vocabulary::BuiltinIri;

/// One holder of a term in the [`TermStore`]. Deliberately neither `Copy`
/// nor `Clone`: [`TermStore::share`] adds a holder, [`TermStore::release`]
/// removes one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TermId(u32);

/// The datatype of a held literal.
pub(crate) enum Datatype {
    Builtin(BuiltinIri),
    Iri(Iri<String>),
}

/// A held language tag, validated when it was read.
pub(crate) struct Language {
    pub(crate) tag: String,
    pub(crate) direction: Option<BaseDirection>,
}

/// A held literal.
pub(crate) struct HeldLiteral {
    pub(crate) lexical: String,
    pub(crate) datatype: Datatype,
    pub(crate) language: Option<Language>,
}

/// A held term.
pub(crate) enum Held {
    Iri(Iri<String>),
    Builtin(BuiltinIri),
    /// A blank-node label, without `_:`.
    Blank(String),
    Literal(HeldLiteral),
    /// An RDF 1.2 triple term: subject, predicate, object.
    Triple([TermId; 3]),
}

struct Slot {
    holders: u32,
    term: Option<Held>,
}

/// Slots of held terms, reused as terms are released.
///
/// Live terms are bounded by the nesting limit and the few terms of the
/// statement being read, so the store stays small however long the
/// document is.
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

    /// Hold `term` with one holder.
    pub(crate) fn hold(&mut self, term: Held) -> TermId {
        let slot = Slot {
            holders: 1,
            term: Some(term),
        };
        match self.vacant.pop() {
            Some(index) => {
                self.slots[index as usize] = slot;
                TermId(index)
            }
            None => {
                let index = u32::try_from(self.slots.len()).expect("held terms are bounded");
                self.slots.push(slot);
                TermId(index)
            }
        }
    }

    pub(crate) fn iri(&mut self, iri: Iri<String>) -> TermId {
        self.hold(Held::Iri(iri))
    }

    pub(crate) fn builtin(&mut self, builtin: BuiltinIri) -> TermId {
        self.hold(Held::Builtin(builtin))
    }

    pub(crate) fn blank(&mut self, label: String) -> TermId {
        self.hold(Held::Blank(label))
    }

    /// Add a holder of `id`'s term.
    pub(crate) fn share(&mut self, id: &TermId) -> TermId {
        self.slots[id.0 as usize].holders += 1;
        TermId(id.0)
    }

    /// Remove a holder; the last one returns the term's buffers to `pool`.
    pub(crate) fn release(&mut self, id: TermId, pool: &mut TextPool) {
        let slot = &mut self.slots[id.0 as usize];
        slot.holders -= 1;
        if slot.holders > 0 {
            return;
        }
        let term = slot.term.take().expect("a held slot has a term");
        self.vacant.push(id.0);
        match term {
            Held::Iri(iri) => pool.give(iri.into_string()),
            Held::Builtin(_) => {}
            Held::Blank(label) => pool.give(label),
            Held::Literal(literal) => {
                pool.give(literal.lexical);
                if let Datatype::Iri(datatype) = literal.datatype {
                    pool.give(datatype.into_string());
                }
                if let Some(language) = literal.language {
                    pool.give(language.tag);
                }
            }
            Held::Triple(parts) => {
                for part in parts {
                    self.release(part, pool);
                }
            }
        }
    }

    /// Take the term of a sole holder, vacating its slot without
    /// recycling its buffers.
    pub(crate) fn take_held(&mut self, id: TermId) -> Held {
        let slot = &mut self.slots[id.0 as usize];
        assert_eq!(slot.holders, 1, "only a sole holder takes a term");
        slot.holders = 0;
        self.vacant.push(id.0);
        slot.term.take().expect("a held slot has a term")
    }

    pub(crate) fn get(&self, id: &TermId) -> &Held {
        self.slots[id.0 as usize]
            .term
            .as_ref()
            .expect("a held slot has a term")
    }

    /// The triple term's parts, if `id` holds one.
    pub(crate) fn triple_parts(&self, id: &TermId) -> Option<&[TermId; 3]> {
        match self.get(id) {
            Held::Triple(parts) => Some(parts),
            _ => None,
        }
    }

}
