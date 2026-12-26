//! The streaming Turtle and TriG writer.

use iri_rfc3987::Iri;
use std::num::NonZeroUsize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    LiteralStyle, RdfVersion, TurtleEncoder, TurtleHeader, WriteError, WriterLimits,
    view::{DatasetItemView, TripleView},
};

mod anonymous;
mod prefixes;

/// Writes statements in input order, without sorting.
///
/// A statement that repeats the subject (and predicate) of the one before it
/// continues it as a predicate (or object) list, and consecutive statements
/// of one named graph share a graph block. The last statement stays open
/// until the next item or [`Self::finish`] ends it.
///
/// Each write preflights at most one serialized item, including the text
/// that ends the open statement, before touching the sink, and returns when
/// the sink has accepted all of it: one sink write per item, so put a buffer
/// in front of a sink whose writes are expensive. Writes never flush. The
/// bytes may stay in a buffer of the sink until [`Self::flush`] or
/// [`Self::finish`].
///
/// To collect a document in memory, use [`TurtleEncoder`], which needs no
/// `async`.
///
/// An interrupted or failed write can leave incomplete output and stops the
/// writer. A validation error emits no bytes for the rejected item.
pub struct TurtleWriter<W> {
    sink: W,
    encoder: TurtleEncoder,
    /// The text of one call.
    // bounded: the item limit and the opening declarations.
    item: Vec<u8>,
    stopped: bool,
}

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
    /// How deep anonymous nodes may nest by default: as deep as the reader
    /// accepts by default.
    pub const DEFAULT_NESTING_LIMIT: usize = TurtleEncoder::DEFAULT_NESTING_LIMIT;
    /// How deep triple terms may nest by default: as deep as the reader
    /// accepts by default.
    pub const DEFAULT_TRIPLE_NESTING_LIMIT: usize = TurtleEncoder::DEFAULT_TRIPLE_NESTING_LIMIT;
    /// The highest limit for triple terms: as deep as the reader's.
    pub const MAX_TRIPLE_NESTING: usize = TurtleEncoder::MAX_TRIPLE_NESTING;

    pub fn new(sink: W, scope: Iri<String>, version: RdfVersion, limit: NonZeroUsize) -> Self {
        Self::with_limits(
            sink,
            scope,
            version,
            WriterLimits {
                item_bytes: limit,
                prefixes: 0,
            },
        )
    }

    /// Construct a writer with explicit limits for items and prefix declarations.
    pub fn with_limits(
        sink: W,
        scope: Iri<String>,
        version: RdfVersion,
        limits: WriterLimits,
    ) -> Self {
        Self::with_encoder(sink, TurtleEncoder::new(scope, version, limits))
    }

    /// Write the text of `encoder` to `sink`.
    pub const fn with_encoder(sink: W, encoder: TurtleEncoder) -> Self {
        Self {
            sink,
            encoder,
            item: Vec::new(),
            stopped: false,
        }
    }

    /// Choose how numbers and Booleans are written. The default is
    /// [`LiteralStyle::Shorthand`].
    #[must_use]
    pub fn with_literal_style(mut self, literals: LiteralStyle) -> Self {
        self.encoder = self.encoder.with_literal_style(literals);
        self
    }

    /// Allow `levels` anonymous nodes inside one another. The default is
    /// [`Self::DEFAULT_NESTING_LIMIT`]. The writer keeps one predicate for
    /// each open node.
    #[must_use]
    pub fn with_nesting_limit(mut self, levels: usize) -> Self {
        self.encoder = self.encoder.with_nesting_limit(levels);
        self
    }

    /// Allow `levels` triple terms inside one another. The default is
    /// [`Self::DEFAULT_TRIPLE_NESTING_LIMIT`], and more than
    /// [`Self::MAX_TRIPLE_NESTING`] counts as that.
    #[must_use]
    pub fn with_triple_nesting_limit(mut self, levels: usize) -> Self {
        self.encoder = self.encoder.with_triple_nesting_limit(levels);
        self
    }

    /// Leave out the `VERSION "1.2"` line that starts an RDF 1.2 document.
    ///
    /// The announcement is optional in RDF 1.2, and an RDF 1.1 reader refuses
    /// it. Without it, a document that uses no RDF 1.2 term is also an RDF 1.1
    /// document.
    #[must_use]
    pub fn without_version_announcement(mut self) -> Self {
        self.encoder = self.encoder.without_version_announcement();
        self
    }

    /// Leave the version and all prefix declarations out of what goes to the
    /// sink, and get them from [`Self::finish_with_header`]: see
    /// [`TurtleEncoder::with_deferred_header`].
    #[must_use]
    pub fn with_deferred_header(mut self) -> Self {
        self.encoder = self.encoder.with_deferred_header();
        self
    }

    /// Write blank node labels as they are: the node `x` becomes `_:x`.
    ///
    /// Labels are the caller's here, and equal labels are one node, so all
    /// nodes must belong to the writer's scope. A node of another scope is
    /// refused with [`WriteError::BlankNodeScope`], and a label that is not a
    /// `BLANK_NODE_LABEL` with [`WriteError::BlankNodeLabel`]. Among the
    /// latter are the labels that [`TurtleReader`](crate::TurtleReader) gives
    /// to anonymous nodes: give those a label of your own.
    ///
    /// Without this, labels are encoded, and any label and scope can be
    /// written.
    #[must_use]
    pub fn preserving_blank_node_labels(mut self) -> Self {
        self.encoder = self.encoder.preserving_blank_node_labels();
        self
    }

    /// Write one Turtle statement. This also works for the TriG default graph.
    ///
    /// Takes a [`TripleView`] of the caller's own text, or a reference to a
    /// structural triple.
    pub async fn write_triple<'a>(
        &mut self,
        triple: impl Into<TripleView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.encode_triple(triple, text))?;
        self.emit().await
    }

    /// Write one TriG dataset item, including a declaration for an empty graph.
    ///
    /// Takes a [`DatasetItemView`] or [`QuadView`](crate::QuadView) of the
    /// caller's own text, or a reference to a structural item or quad.
    pub async fn write_dataset_item<'a>(
        &mut self,
        item: impl Into<DatasetItemView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage(|encoder, text| encoder.encode_dataset_item(item, text))?;
        self.emit().await
    }

    /// Flush the sink, so that every written item leaves its buffers.
    ///
    /// The last statement stays open: the text that ends it is written with
    /// the next item or by [`Self::finish`]. A cancelled flush loses nothing
    /// and can be repeated; a failed one stops the writer.
    pub async fn flush(&mut self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.sink.flush().await.map_err(|error| {
            self.stopped = true;
            WriteError::Io(error)
        })
    }

    /// End the open statement, flush, and return the sink after a
    /// successful document write.
    ///
    /// # Errors
    ///
    /// [`WriteError::OpenAnonymousNode`] while an anonymous node is open: the
    /// document is incomplete.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        self.end().await?;
        Ok(self.sink)
    }

    /// As [`Self::finish`], and return what goes in front of the text that the
    /// sink has. It is empty without [`Self::with_deferred_header`].
    ///
    /// # Errors
    ///
    /// As [`Self::finish`].
    pub async fn finish_with_header(mut self) -> Result<(W, TurtleHeader), WriteError> {
        self.end().await?;
        let header = self.encoder.header();
        Ok((self.sink, header))
    }

    /// Write what ends the document.
    async fn end(&mut self) -> Result<(), WriteError> {
        self.stage(TurtleEncoder::finish)?;
        self.emit().await?;
        self.sink.flush().await.map_err(WriteError::Io)
    }

    /// Have `encode` put the text of one call into the item buffer.
    #[inline(always)]
    fn stage(
        &mut self,
        encode: impl FnOnce(&mut TurtleEncoder, &mut Vec<u8>) -> Result<(), WriteError>,
    ) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.item.clear();
        encode(&mut self.encoder, &mut self.item)
    }

    #[inline(always)]
    async fn emit(&mut self) -> Result<(), WriteError> {
        self.stopped = true;
        self.sink
            .write_all(&self.item)
            .await
            .map_err(WriteError::Io)?;
        self.stopped = false;
        Ok(())
    }
}
