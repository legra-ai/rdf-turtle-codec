//! Writing anonymous nodes as `[ … ]`, property by property.

use tokio::io::AsyncWrite;

use super::TurtleWriter;
use crate::{
    WriteError,
    view::{GraphView, IriView, ObjectView, SubjectView},
};

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
    /// Write the statement `subject predicate [` and leave the anonymous node
    /// `[` open for its properties.
    ///
    /// [`Self::write_property`] and [`Self::begin_nested_anonymous`] add the
    /// properties, and [`Self::end_anonymous`] writes the `]`. Until then the
    /// writer refuses other items with [`WriteError::OpenAnonymousNode`]. The
    /// node has no label, so nothing else in the document can mention it: the
    /// caller vouches that nothing has to.
    ///
    /// # Errors
    ///
    /// Everything that [`Self::write_dataset_item`] refuses in the graph name,
    /// the subject or the predicate, and [`WriteError::NestingLimit`] when
    /// [`Self::with_nesting_limit`] allows no nesting.
    pub async fn begin_anonymous<'a>(
        &mut self,
        graph: impl Into<GraphView<'a>>,
        subject: impl Into<SubjectView<'a>>,
        predicate: impl Into<IriView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.begin_anonymous(graph, subject, predicate, text))?;
        self.emit().await
    }

    /// Write `predicate [` in the innermost open anonymous node and leave the
    /// new node open.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and
    /// [`WriteError::NestingLimit`] when as many are open as
    /// [`Self::with_nesting_limit`] allows.
    pub async fn begin_nested_anonymous<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.begin_nested_anonymous(predicate, text))?;
        self.emit().await
    }

    /// Write one property of the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub async fn write_property<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        object: impl Into<ObjectView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.encode_property(predicate, object, text))?;
        self.emit().await
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub async fn end_anonymous(&mut self) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.end_anonymous(text))?;
        self.emit().await
    }
}
