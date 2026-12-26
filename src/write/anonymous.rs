//! Writing anonymous nodes as `[ … ]`, property by property.

use iri_namespace::NameSyntax;
use tokio::io::AsyncWrite;

use super::TurtleWriter;
use crate::{
    WriteError,
    view::{GraphView, IriView, ObjectView, SubjectView},
    write_anonymous::Continuation,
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
        if self.nesting == 0 {
            return Err(WriteError::NestingLimit);
        }
        let graph = graph.into();
        let syntax = match graph {
            GraphView::Default => NameSyntax::Turtle,
            GraphView::Iri(_) | GraphView::BlankNode(_) => NameSyntax::TriG,
        };
        self.stage(syntax, &graph, &subject.into(), predicate.into(), None)?;
        self.anonymous.begin();
        self.anonymous_syntax = syntax;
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
        if self.anonymous.count() >= self.nesting {
            return Err(WriteError::NestingLimit);
        }
        self.stage_property(predicate.into(), None)?;
        self.anonymous.begin();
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
        self.stage_property(predicate.into(), Some(&object.into()))?;
        self.emit().await
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub async fn end_anonymous(&mut self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if !self.anonymous.is_open() {
            return Err(WriteError::NoAnonymousNode);
        }
        self.item.clear();
        let end = self.anonymous.closing();
        self.item.extend_from_slice(end.as_bytes());
        self.anonymous.end();
        self.emit().await
    }

    /// Encode a property of the innermost open anonymous node, with `object`
    /// or with a new anonymous node.
    fn stage_property(
        &mut self,
        predicate: IriView<'_>,
        object: Option<&ObjectView<'_>>,
    ) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        let continuation = self
            .anonymous
            .continuation(predicate.as_str())
            .ok_or(WriteError::NoAnonymousNode)?;
        let nesting = self.triple_nesting;
        self.prefix_use.start_item(false);
        let mut encoder = self.item_encoder(self.anonymous_syntax);
        encoder.push(continuation.separator())?;
        if continuation != Continuation::Object {
            encoder.predicate(predicate)?;
            encoder.push_byte(b' ')?;
        }
        encoder.object_or_anonymous(object, nesting)?;
        self.anonymous.record(predicate.as_str());
        Ok(())
    }
}
