//! The handle a pull lends: the item stays in the reader until it is read.

use rdf_structural_model::DatasetItem;

use super::{Core, emitted::Emitted};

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
        self.item
            .view(&self.core.store, &self.core.view_context())
    }
}
