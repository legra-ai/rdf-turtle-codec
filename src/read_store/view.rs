//! Borrowed views of held terms, as the structural model's values.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, GraphName, Literal, LiteralFacets, LiteralMetadata, Subject, Term,
    Triple,
};

use super::{Datatype, Held, HeldLiteral, LanguageTags, TermId, TermStore};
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
        match self.get(id) {
            Held::Iri(iri) => iri.borrow(),
            Held::Builtin(builtin) => cx.vocabulary.get(*builtin).borrow(),
            _ => unreachable!("the grammar holds an IRI here"),
        }
    }

    pub(crate) fn subject_view<'a>(
        &'a self,
        id: &TermId,
        cx: &ViewContext<'a>,
    ) -> Subject<&'a str> {
        match self.get(id) {
            Held::Blank(label) => Subject::BlankNode(Self::blank_view(label, cx)),
            _ => Subject::Iri(self.iri_view(id, cx)),
        }
    }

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
        match self.get(id) {
            Held::Iri(_) | Held::Builtin(_) => Term::Iri(self.iri_view(id, cx)),
            Held::Blank(label) => Term::BlankNode(Self::blank_view(label, cx)),
            Held::Literal(literal) => Term::Literal(Self::literal_view(literal, cx)),
            Held::Triple(parts) => Term::triple(self.triple_view(parts, cx)),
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

    fn blank_view<'a>(label: &'a str, cx: &ViewContext<'a>) -> BlankNodeId<&'a str> {
        BlankNodeId::try_new(cx.scope.borrow(), label).expect("held labels are nonempty")
    }

    pub(crate) fn literal_view<'a>(
        literal: &'a HeldLiteral,
        cx: &ViewContext<'a>,
    ) -> Literal<&'a str> {
        Literal::try_new(literal.lexical.as_str(), Self::metadata(literal, cx))
            .expect("held literals were checked when read")
    }

    pub(crate) fn metadata<'a>(
        literal: &'a HeldLiteral,
        cx: &ViewContext<'a>,
    ) -> LiteralMetadata<&'a str> {
        let datatype = match &literal.datatype {
            Datatype::Builtin(builtin) => cx.vocabulary.get(*builtin).borrow(),
            Datatype::Iri(iri) => iri.borrow(),
        };
        let facets = match &literal.language {
            None => LiteralFacets::None,
            Some(language) => {
                let tag = cx.tags.view(language.tag.as_str());
                match language.direction {
                    None => LiteralFacets::Language(tag),
                    Some(direction) => LiteralFacets::Directional {
                        language: tag,
                        direction,
                    },
                }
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
