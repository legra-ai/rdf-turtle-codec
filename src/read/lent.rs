//! The handle a pull lends: the item stays in the reader until it is read.

use borrow_or_share::Bos;
use rdf_structural_model::{
    BlankNodeId, BlankNodeLabel, BlankNodeOrigin, DatasetItem, DatatypeOrigin,
};

use super::{Core, StatementOrdinal, emitted::Emitted};

/// One item lent by [`super::TurtleReader::lend_item`], valid until the
/// next pull.
///
/// The handle is two references; its terms stay in the reader's slots.
/// [`LentItem::item`] views them as borrowed model values, built only when
/// asked for.
#[derive(Clone, Copy)]
pub struct LentItem<'a> {
    core: &'a Core,
    item: &'a Emitted,
}

impl<'a> LentItem<'a> {
    pub(super) fn new(core: &'a Core, item: &'a Emitted) -> Self {
        Self { core, item }
    }

    /// Whether the item is a statement rather than a graph declaration.
    pub fn is_quad(&self) -> bool {
        matches!(self.item, Emitted::Quad(..))
    }

    /// Whether the item declares a TriG graph block.
    pub fn is_graph(&self) -> bool {
        matches!(self.item, Emitted::Graph(_))
    }

    /// The item as borrowed model values.
    pub fn item(&self) -> DatasetItem<&'a str> {
        self.item.view(&self.core.store, &self.core.view_context())
    }

    /// Whether the document labelled `blank`, a node of this item, or its
    /// syntax implied it. See [`super::TurtleReader::blank_node_origin`].
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::origin(blank.label())
    }

    /// Whether the document wrote the datatype of the statement's literal, or
    /// its syntax implied it. See [`super::TurtleReader::datatype_origin`].
    pub fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.item.datatype_origin(&self.core.store)
    }

    /// Which statement or graph block of the document the item came from.
    pub fn statement_ordinal(&self) -> StatementOrdinal {
        self.core.statement_ordinal()
    }
}
