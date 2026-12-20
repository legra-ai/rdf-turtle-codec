//! rdf-turtle-codec writing from a caller's own storage: oxrdf quads,
//! viewed without copying and without validating their IRIs again.

use std::collections::HashMap;

use iri_namespace::PrefixLabel;
use oxrdf::{
    BlankNode, BlankNodeRef, GraphNameRef, LiteralRef, NamedNodeRef, NamedOrBlankNode,
    NamedOrBlankNodeRef, Quad as OxQuad, Term, TermRef, vocab::xsd,
};
use rdf_turtle_codec::{
    BlankNodeView, GraphView, IriView, LanguageView, LiteralView, ObjectView, QuadView, RdfVersion,
    SubjectView, TripleView, TurtleWriter, WriterLimits,
};

use crate::{
    ours::Ours,
    subjects::{Format, Sink},
};

const SCOPE: &str = "urn:bench:document";

impl Ours {
    /// Name blank nodes as briefly as our reader does. oxttl gives anonymous
    /// nodes labels of 32 digits, which would make this writer's output 65 %
    /// longer than that of the owned statements it is compared with.
    pub fn short_labels(mut quads: Vec<OxQuad>) -> Vec<OxQuad> {
        let mut labels = HashMap::new();
        let mut short = |node: &BlankNode| {
            let next = labels.len();
            let label = *labels.entry(node.clone()).or_insert(next);
            BlankNode::new_unchecked(format!("b{label}"))
        };
        for quad in &mut quads {
            if let NamedOrBlankNode::BlankNode(node) = &quad.subject {
                quad.subject = short(node).into();
            }
            if let Term::BlankNode(node) = &quad.object {
                quad.object = short(node).into();
            }
        }
        quads
    }

    pub fn write_views<W: Sink>(&self, format: Format, quads: &[OxQuad], sink: W) -> W {
        self.runtime.block_on(async {
            let limits = WriterLimits {
                item_bytes: Self::limit(),
                prefixes: Self::PREFIXES.len(),
            };
            let mut writer =
                TurtleWriter::with_limits(sink, Self::iri(SCOPE), RdfVersion::V11, limits);
            for (label, namespace) in Self::PREFIXES {
                let label = PrefixLabel::try_new(label).expect("valid label");
                writer
                    .write_prefix(&label, &Self::iri(namespace))
                    .await
                    .expect("writes");
            }
            for quad in quads {
                match format {
                    Format::Turtle => writer.write_triple(OxView::triple(quad)).await,
                    Format::TriG => writer.write_dataset_item(OxView::quad(quad)).await,
                }
                .expect("writes");
            }
            writer.finish().await.expect("complete")
        })
    }
}

/// Views of oxrdf statements.
struct OxView;

impl OxView {
    #[inline]
    fn quad(quad: &OxQuad) -> QuadView<'_> {
        let graph = match quad.graph_name.as_ref() {
            GraphNameRef::NamedNode(node) => GraphView::Iri(OxView::iri(node)),
            GraphNameRef::BlankNode(node) => GraphView::BlankNode(OxView::blank(node)),
            GraphNameRef::DefaultGraph => GraphView::Default,
        };
        QuadView::new(OxView::triple(quad), graph)
    }

    #[inline]
    fn triple(quad: &OxQuad) -> TripleView<'_> {
        let subject = match quad.subject.as_ref() {
            NamedOrBlankNodeRef::NamedNode(node) => SubjectView::Iri(OxView::iri(node)),
            NamedOrBlankNodeRef::BlankNode(node) => SubjectView::BlankNode(OxView::blank(node)),
        };
        let object = match quad.object.as_ref() {
            TermRef::NamedNode(node) => ObjectView::Iri(OxView::iri(node)),
            TermRef::BlankNode(node) => ObjectView::BlankNode(OxView::blank(node)),
            TermRef::Literal(literal) => ObjectView::Literal(OxView::literal(literal)),
            // oxrdf's `rdf-12` feature (enabled by other dev-dependencies)
            // adds triple terms; the generated corpus has none.
            #[allow(unreachable_patterns)]
            _ => unreachable!("the benchmark corpus has no triple terms"),
        };
        TripleView::new(subject, OxView::iri(quad.predicate.as_ref()), object)
    }

    // A `NamedNode` was validated when it was built.
    #[inline]
    fn iri(node: NamedNodeRef<'_>) -> IriView<'_> {
        IriView::new_unchecked(node.as_str())
    }

    #[inline]
    fn blank(node: BlankNodeRef<'_>) -> BlankNodeView<'_> {
        BlankNodeView::try_new(IriView::new_unchecked(SCOPE), node.as_str())
            .expect("a blank node has a label")
    }

    #[inline]
    fn literal(literal: LiteralRef<'_>) -> LiteralView<'_> {
        if let Some(language) = literal.language() {
            LiteralView::language_tagged(literal.value(), LanguageView::new_unchecked(language))
        } else if literal.datatype() == xsd::STRING {
            LiteralView::string(literal.value())
        } else {
            LiteralView::typed(literal.value(), OxView::iri(literal.datatype()))
                .expect("an ordinary datatype")
        }
    }
}
