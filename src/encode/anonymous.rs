//! Encoding anonymous nodes as `[ … ]`, property by property.

use iri_namespace::NameSyntax;

use super::{TurtleEncoder, output::ItemOutput};
use crate::{
    WriteError,
    view::{GraphView, IriView, ObjectView, SubjectView},
    write_anonymous::Continuation,
};

impl TurtleEncoder {
    /// Append the statement `subject predicate [` and leave the anonymous node
    /// `[` open for its properties.
    ///
    /// [`Self::encode_property`] and [`Self::begin_nested_anonymous`] add the
    /// properties, and [`Self::end_anonymous`] appends the `]`. Until then the
    /// encoder refuses other items with [`WriteError::OpenAnonymousNode`]. The
    /// node has no label, so nothing else in the document can mention it: the
    /// caller vouches that nothing has to.
    ///
    /// # Errors
    ///
    /// Everything that [`Self::encode_dataset_item`] refuses in the graph name,
    /// the subject or the predicate, and [`WriteError::NestingLimit`] when
    /// [`Self::with_nesting_limit`] allows no nesting.
    pub fn begin_anonymous<'a>(
        &mut self,
        graph: impl Into<GraphView<'a>>,
        subject: impl Into<SubjectView<'a>>,
        predicate: impl Into<IriView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        if self.nesting == 0 {
            return Err(WriteError::NestingLimit);
        }
        let graph = graph.into();
        let syntax = match graph {
            GraphView::Default => NameSyntax::Turtle,
            GraphView::Iri(_) | GraphView::BlankNode(_) => NameSyntax::TriG,
        };
        self.stage(
            syntax,
            &graph,
            &subject.into(),
            predicate.into(),
            None,
            text,
        )?;
        self.anonymous.begin();
        self.anonymous_syntax = syntax;
        Ok(())
    }

    /// Append `predicate [` in the innermost open anonymous node and leave the
    /// new node open.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node, and
    /// [`WriteError::NestingLimit`] when as many are open as
    /// [`Self::with_nesting_limit`] allows.
    pub fn begin_nested_anonymous<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        if self.anonymous.count() >= self.nesting {
            return Err(WriteError::NestingLimit);
        }
        self.stage_property(predicate.into(), None, text)?;
        self.anonymous.begin();
        Ok(())
    }

    /// Append one property of the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub fn encode_property<'a>(
        &mut self,
        predicate: impl Into<IriView<'a>>,
        object: impl Into<ObjectView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_property(predicate.into(), Some(&object.into()), text)
    }

    /// End the innermost open anonymous node.
    ///
    /// # Errors
    ///
    /// [`WriteError::NoAnonymousNode`] without an open node.
    pub fn end_anonymous(&mut self, text: &mut Vec<u8>) -> Result<(), WriteError> {
        if !self.anonymous.is_open() {
            return Err(WriteError::NoAnonymousNode);
        }
        text.extend_from_slice(self.anonymous.closing().as_bytes());
        self.anonymous.end();
        Ok(())
    }

    /// Encode a property of the innermost open anonymous node, with `object`
    /// or with a new anonymous node.
    fn stage_property(
        &mut self,
        predicate: IriView<'_>,
        object: Option<&ObjectView<'_>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        let continuation = self
            .anonymous
            .continuation(predicate.as_str())
            .ok_or(WriteError::NoAnonymousNode)?;
        self.prefix_use.start_item(false);
        let mut output = ItemOutput::after(text);
        let encoded = self.property(continuation, predicate, object, &mut output);
        if self.prefix_use.needs_declarations() {
            self.defer_declarations(encoded, &mut output, |encoder, output| {
                encoder.property(continuation, predicate, object, output)
            })?;
        } else {
            output.keep_if(encoded)?;
        }
        self.anonymous.record(predicate.as_str());
        Ok(())
    }

    fn property(
        &mut self,
        continuation: Continuation,
        predicate: IriView<'_>,
        object: Option<&ObjectView<'_>>,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        let nesting = self.triple_nesting;
        let mut encoder = self.item_encoder(self.anonymous_syntax, output);
        encoder.push(continuation.separator())?;
        if continuation != Continuation::Object {
            encoder.predicate(predicate)?;
            encoder.push_byte(b' ')?;
        }
        encoder.object_or_anonymous(object, nesting)
    }
}
