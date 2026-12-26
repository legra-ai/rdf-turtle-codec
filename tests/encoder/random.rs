//! Random statements, the same ones in each run.

use rdf_turtle_codec::{
    BlankNodeView, GraphView, IriView, LanguageView, LiteralView, ObjectView, QuadView,
    SubjectView, TripleView,
};

const IRIS: [&str; 7] = [
    "urn:e:x",
    "urn:e:a/y",
    "urn:e:a/y.z,",
    "http://e.org/b#z",
    "http://e.org/c#z",
    "http://e.org/d/z",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
];

/// The terms of a statement.
pub(super) struct Made {
    pub(super) graph: GraphView<'static>,
    pub(super) subject: SubjectView<'static>,
    pub(super) predicate: IriView<'static>,
    pub(super) object: ObjectView<'static>,
}

impl Made {
    pub(super) fn triple(&self) -> TripleView<'static> {
        TripleView::new(self.subject, self.predicate, self.object)
    }

    pub(super) fn quad(&self) -> QuadView<'static> {
        QuadView::new(self.triple(), self.graph)
    }
}

/// The SplitMix64 generator: the same numbers in each run.
pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((bits ^ (bits >> 31)) % limit as u64).unwrap()
    }

    pub(super) fn iri(&mut self) -> IriView<'static> {
        IriView::new_unchecked(IRIS[self.below(IRIS.len())])
    }

    fn blank(&mut self) -> BlankNodeView<'static> {
        let scope = ["urn:scope", "urn:other"][self.below(2)];
        let label = ["n", "m"][self.below(2)];
        BlankNodeView::try_new(IriView::new_unchecked(scope), label).unwrap()
    }

    pub(super) fn statement(&mut self, trig: bool) -> Made {
        let subject = match self.below(4) {
            0 => SubjectView::BlankNode(self.blank()),
            _ => SubjectView::Iri(self.iri()),
        };
        let object = match self.below(8) {
            0 => ObjectView::BlankNode(self.blank()),
            1 => ObjectView::Literal(LiteralView::string("a \"b\"\n\u{1}é")),
            2 => ObjectView::Literal(LiteralView::typed("1", self.iri()).unwrap()),
            3 => {
                let integer = "http://www.w3.org/2001/XMLSchema#integer";
                let integer = IriView::new_unchecked(integer);
                ObjectView::Literal(LiteralView::typed("12", integer).unwrap())
            }
            4 => ObjectView::Literal(LiteralView::language_tagged(
                "a",
                LanguageView::new_unchecked("en"),
            )),
            _ => ObjectView::Iri(self.iri()),
        };
        let graph = match self.below(6) {
            0 if trig => GraphView::Iri(self.iri()),
            1 if trig => GraphView::BlankNode(self.blank()),
            _ => GraphView::Default,
        };
        Made {
            graph,
            subject,
            predicate: self.iri(),
            object,
        }
    }
}
