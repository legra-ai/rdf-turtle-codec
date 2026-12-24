//! The item a pull produced, held until the next pull.

use rdf_structural_model::{DatasetItem, DatatypeOrigin, Quad};

use crate::read_store::{TermId, TermStore, ViewContext};

/// One item, as holders of its terms.
pub(super) enum Emitted {
    /// A statement and the graph it is in (`None`: the default graph).
    Quad([TermId; 3], Option<TermId>),
    /// A graph declaration.
    Graph(Option<TermId>),
}

impl Emitted {
    /// Inlined, so that the item is built where the caller wants it.
    #[inline(always)]
    pub(super) fn view<'a>(
        &'a self,
        store: &'a TermStore,
        cx: &ViewContext<'a>,
    ) -> DatasetItem<&'a str> {
        match self {
            Self::Quad(triple, graph) => DatasetItem::Quad(Quad::new(
                store.triple_view(triple, cx),
                store.graph_view(graph.as_ref(), cx),
            )),
            Self::Graph(graph) => DatasetItem::Graph(store.graph_view(graph.as_ref(), cx)),
        }
    }

    /// How the literal of the statement got its datatype.
    pub(super) fn datatype_origin(&self, store: &TermStore) -> Option<DatatypeOrigin> {
        match self {
            Self::Quad([_, _, object], _) => store.datatype_origin(object),
            Self::Graph(_) => None,
        }
    }

    pub(super) fn release(self, store: &mut TermStore) {
        match self {
            Self::Quad(triple, graph) => {
                for term in triple {
                    store.release(term);
                }
                if let Some(graph) = graph {
                    store.release(graph);
                }
            }
            Self::Graph(graph) => {
                if let Some(graph) = graph {
                    store.release(graph);
                }
            }
        }
    }
}
