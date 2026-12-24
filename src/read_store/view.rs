//! Borrowed views of held terms, as the structural model's values.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, GraphName, Literal, LiteralFacets, LiteralMetadata, Subject, Term, Triple,
};

use super::{Datatype, LanguageTags, Shape, Slot, TermId, TermStore};
use crate::read_vocabulary::{BuiltinIri, Vocabulary};

/// What a view needs besides the store: the blank-node scope and the
/// built-in IRIs.
pub(crate) struct ViewContext<'a> {
    pub(crate) scope: &'a Iri<String>,
    pub(crate) vocabulary: &'a Vocabulary,
    pub(crate) tags: &'a LanguageTags,
}

impl TermStore {
    pub(crate) fn iri_view<'a>(&'a self, id: &TermId, cx: &ViewContext<'a>) -> Iri<&'a str> {
        let slot = self.get(id);
        match slot.shape {
            Shape::Iri => self.iri_of(slot).borrow(),
            Shape::Builtin(builtin) => cx.vocabulary.get(builtin).borrow(),
            _ => unreachable!("the grammar holds an IRI here"),
        }
    }

    pub(crate) fn subject_view<'a>(
        &'a self,
        id: &TermId,
        cx: &ViewContext<'a>,
    ) -> Subject<&'a str> {
        let slot = self.get(id);
        match slot.shape {
            Shape::Blank => Subject::BlankNode(Self::blank_view(slot, cx)),
            _ => Subject::Iri(self.iri_view(id, cx)),
        }
    }

    #[inline]
    pub(crate) fn graph_view<'a>(
        &'a self,
        id: Option<&TermId>,
        cx: &ViewContext<'a>,
    ) -> GraphName<&'a str> {
        match id {
            None => GraphName::Default,
            Some(id) => match self.subject_view(id, cx) {
                Subject::Iri(iri) => GraphName::Iri(iri),
                Subject::BlankNode(blank) => GraphName::BlankNode(blank),
                Subject::Extension(never) => match never {},
            },
        }
    }

    /// The term; a triple term allocates its structural box.
    pub(crate) fn term_view<'a>(&'a self, id: &TermId, cx: &ViewContext<'a>) -> Term<&'a str> {
        let slot = self.get(id);
        match &slot.shape {
            Shape::Iri | Shape::Builtin(_) => Term::Iri(self.iri_view(id, cx)),
            Shape::Blank => Term::BlankNode(Self::blank_view(slot, cx)),
            Shape::Literal { .. } => Term::Literal(self.literal_view(slot, cx)),
            Shape::Triple(parts) => Term::triple(self.triple_view(parts, cx)),
        }
    }

    pub(crate) fn triple_view<'a>(
        &'a self,
        [subject, predicate, object]: &[TermId; 3],
        cx: &ViewContext<'a>,
    ) -> Triple<&'a str> {
        Triple::new(
            self.subject_view(subject, cx),
            self.iri_view(predicate, cx),
            self.term_view(object, cx),
        )
    }

    fn blank_view<'a>(slot: &'a Slot, cx: &ViewContext<'a>) -> BlankNodeId<&'a str> {
        BlankNodeId::try_new(cx.scope.borrow(), slot.text()).expect("held labels are nonempty")
    }

    fn literal_view<'a>(&'a self, slot: &'a Slot, cx: &ViewContext<'a>) -> Literal<&'a str> {
        Literal::try_new(slot.text(), self.metadata(slot, cx))
            .expect("held literals were checked when read")
    }

    fn metadata<'a>(&'a self, slot: &'a Slot, cx: &ViewContext<'a>) -> LiteralMetadata<&'a str> {
        let Shape::Literal {
            datatype,
            language,
            direction,
            ..
        } = slot.shape
        else {
            unreachable!("a literal slot")
        };
        let datatype = match datatype {
            Datatype::Builtin(builtin) => cx.vocabulary.get(builtin).borrow(),
            Datatype::Custom => self.iri_of(slot).borrow(),
        };
        let facets = if !language {
            LiteralFacets::None
        } else {
            let tag = cx.tags.view(slot.tag());
            match direction {
                None => LiteralFacets::Language(tag),
                Some(direction) => LiteralFacets::Directional {
                    language: tag,
                    direction,
                },
            }
        };
        LiteralMetadata::new(datatype, facets)
    }
}

impl BuiltinIri {
    /// The datatype a literal without `^^` takes.
    pub(crate) fn implied_datatype(language: bool, directional: bool) -> Self {
        match (language, directional) {
            (false, _) => Self::XsdString,
            (true, false) => Self::LangString,
            (true, true) => Self::DirLangString,
        }
    }
}
