//! What the parser tells the [`Trail`] about the tokens it takes. Each method
//! does nothing for a reader that skips comments.

use rdf_structural_model::{Subject, Triple};

use super::{Core, Halt};
use crate::{
    read::{
        owned::IntoOwned,
        trail::{Sight, Trail},
        window::Capture,
    },
    read_store::TermId,
    read_vocabulary::BuiltinIri,
};

impl Core {
    pub(in crate::read) fn follow_comments(&mut self) {
        self.trail = Some(Box::new(Trail::new()));
    }

    pub(in crate::read) fn trail_mut(&mut self) -> Option<&mut Trail> {
        self.trail.as_deref_mut()
    }

    pub(super) fn undo_sights(&mut self) {
        if let Some(trail) = &mut self.trail {
            trail.undo();
        }
    }

    /// The steps since the last call are done.
    pub(in crate::read) fn place_comments(&mut self, capture: Option<&mut Capture>) {
        if let (Some(trail), Some(capture)) = (&mut self.trail, capture) {
            trail.follow(capture);
        }
    }

    #[inline]
    pub(super) fn saw_subject(&mut self, at: u64, subject: &TermId) -> Result<(), Halt> {
        self.see(at, |core| Ok(Sight::Subject(core.owned_subject(subject)?)))
    }

    #[inline]
    pub(super) fn saw_property(
        &mut self,
        at: u64,
        subject: &TermId,
        predicate: &TermId,
    ) -> Result<(), Halt> {
        self.see(at, |core| {
            let predicate = core.store.iri_view(predicate, &core.view_context());
            Ok(Sight::Property(
                core.owned_subject(subject)?,
                predicate.to_owned(),
            ))
        })
    }

    /// `statement` has no predicate for a member of a collection.
    #[inline]
    pub(super) fn saw_value(
        &mut self,
        at: u64,
        statement: (&TermId, Option<&TermId>, &TermId),
    ) -> Result<(), Halt> {
        self.see(at, |core| Ok(Sight::Value(core.owned_triple(statement)?)))
    }

    #[inline]
    pub(super) fn opened_value(
        &mut self,
        at: u64,
        statement: (&TermId, Option<&TermId>, &TermId),
    ) -> Result<(), Halt> {
        self.see(at, |core| Ok(Sight::Open(core.owned_triple(statement)?)))
    }

    #[inline]
    pub(super) fn closed_value(
        &mut self,
        at: u64,
        statement: (&TermId, Option<&TermId>, &TermId),
    ) -> Result<(), Halt> {
        self.see(at, |core| Ok(Sight::Closed(core.owned_triple(statement)?)))
    }

    #[inline]
    pub(super) fn opened_nested(&mut self, at: u64, is_value: bool) -> Result<(), Halt> {
        self.see(at, |_| Ok(Sight::Nested { is_value }))
    }

    #[inline]
    pub(super) fn ended(&mut self, at: u64, subject: &TermId) -> Result<(), Halt> {
        self.see(at, |core| Ok(Sight::End(core.owned_subject(subject)?)))
    }

    #[inline]
    pub(super) fn opened_graph(&mut self, at: u64, graph: Option<&TermId>) -> Result<(), Halt> {
        self.see(at, |core| {
            let name = graph.map(|graph| core.owned_subject(graph)).transpose()?;
            Ok(Sight::OpenGraph(name))
        })
    }

    #[inline]
    pub(super) fn closed_graph(&mut self, at: u64) -> Result<(), Halt> {
        self.see(at, |core| {
            let name = core.graph.iter().flatten().next();
            let name = name.map(|graph| core.owned_subject(graph)).transpose()?;
            Ok(Sight::CloseGraph(name))
        })
    }

    /// `label` is the prefix that the directive declared.
    #[inline]
    pub(super) fn saw_directive(&mut self, at: u64, label: Option<&str>) -> Result<(), Halt> {
        self.see(at, |core| {
            let binding = label.and_then(|label| core.prefixes().get(label));
            Ok(Sight::Directive(
                binding.map(|it| it.namespace().as_str().to_owned()),
            ))
        })
    }

    #[inline]
    pub(super) fn finished(&mut self, at: u64) -> Result<(), Halt> {
        self.see(at, |_| Ok(Sight::Finish))
    }

    #[inline]
    fn see(
        &mut self,
        at: u64,
        sight: impl FnOnce(&Self) -> Result<Sight, Halt>,
    ) -> Result<(), Halt> {
        if self.trail.is_none() {
            return Ok(());
        }
        let sight = sight(self)?;
        if let Some(trail) = &mut self.trail {
            trail.see(at, sight);
        }
        Ok(())
    }

    fn owned_subject(&self, subject: &TermId) -> Result<Subject, Halt> {
        let view = self.store.subject_view(subject, &self.view_context());
        Ok(view.into_owned()?)
    }

    fn owned_triple(
        &self,
        (subject, predicate, object): (&TermId, Option<&TermId>, &TermId),
    ) -> Result<Triple, Halt> {
        let context = self.view_context();
        let predicate = match predicate {
            Some(predicate) => self.store.iri_view(predicate, &context),
            None => self.vocabulary.get(BuiltinIri::First).borrow(),
        };
        let object = self.store.term_view(object, &context).into_owned()?;
        Ok(Triple::new(
            self.owned_subject(subject)?,
            predicate.to_owned(),
            object,
        ))
    }
}
