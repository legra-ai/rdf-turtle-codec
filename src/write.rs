//! The streaming Turtle and TriG writer.

use iri_namespace::{NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax, RedeclarationPolicy};
use iri_rfc3987::Iri;
use std::num::NonZeroUsize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    LiteralStyle, RdfVersion, WriteError, WriterLimits,
    view::{DatasetItemView, GraphView, TripleView},
    write_encoder::Encoder,
    write_group::{Join, NodeRef, StatementGroup},
    write_labels::BlankNodeLabels,
    write_namespace::NamespaceCache,
};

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
/// An interrupted or failed write can leave incomplete output and stops the
/// writer. A validation error emits no bytes for the rejected item.
pub struct TurtleWriter<W> {
    sink: W,
    scope: Iri<String>,
    version: RdfVersion,
    limits: WriterLimits,
    literals: LiteralStyle,
    labels: BlankNodeLabels,
    prefixes: PrefixMap,
    namespaces: NamespaceCache,
    trig_namespaces: NamespaceCache,
    group: StatementGroup,
    item: Vec<u8>,
    stopped: bool,
    started: bool,
}

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
    const NESTING: usize = 32;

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
        Self {
            sink,
            scope,
            version,
            limits,
            literals: LiteralStyle::default(),
            labels: BlankNodeLabels::Encoded,
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            namespaces: NamespaceCache::new(NameSyntax::Turtle),
            trig_namespaces: NamespaceCache::new(NameSyntax::TriG),
            group: StatementGroup::new(),
            item: Vec::new(),
            stopped: false,
            started: false,
        }
    }

    /// Choose how numbers and Booleans are written. The default is
    /// [`LiteralStyle::Shorthand`].
    #[must_use]
    pub fn with_literal_style(mut self, literals: LiteralStyle) -> Self {
        self.literals = literals;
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
        self.labels = BlankNodeLabels::Preserved;
        self
    }

    /// Write a prefix declaration before using its binding in later items.
    ///
    /// An empty label sets the default prefix. The label must also be a
    /// Turtle `PN_PREFIX`. Redeclaring a label replaces the mapping after a
    /// successful write.
    pub async fn write_prefix<T: AsRef<str>>(
        &mut self,
        label: &PrefixLabel<T>,
        namespace: &Iri<String>,
    ) -> Result<(), WriteError> {
        let limit = self.limits.prefixes;
        let closing = self.group.closing();
        let mut encoder = self.encoder(NameSyntax::Turtle, closing)?;
        if encoder.prefixes.len() == limit && encoder.prefixes.get(label.as_str()).is_none() {
            return Err(WriteError::PrefixLimit { limit });
        }
        if !NameSyntax::Turtle.accepts_prefix(label) {
            return Err(WriteError::InvalidPrefix);
        }
        let declaration =
            PrefixSyntax::Sparql.format_declaration(label.as_str(), namespace.as_str());
        encoder.push(&declaration)?;
        encoder.push("\n")?;
        self.emit().await?;
        self.group.close();
        self.namespaces.clear();
        self.trig_namespaces.clear();
        // Replace policy: redeclaration never fails.
        self.prefixes
            .declare(label.to_owned_label(), namespace.clone())
            .map_err(|_| WriteError::InvalidPrefix)?;
        Ok(())
    }

    /// Write one Turtle statement. This also works for the TriG default graph.
    ///
    /// Takes a [`TripleView`] of the caller's own text, or a reference to a
    /// structural triple.
    pub async fn write_triple<'a>(
        &mut self,
        triple: impl Into<TripleView<'a>>,
    ) -> Result<(), WriteError> {
        self.stage_statement(NameSyntax::Turtle, &GraphView::Default, &triple.into())?;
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
        match item.into() {
            DatasetItemView::Graph(graph) => {
                let closing = self.group.closing();
                let mut encoder = self.encoder(NameSyntax::TriG, closing)?;
                encoder.graph(&graph)?;
                encoder.push("{ }\n")?;
                self.group.close();
            }
            DatasetItemView::Quad(quad) => {
                self.stage_statement(NameSyntax::TriG, &quad.graph, &quad.triple)?;
            }
        }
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
    pub async fn finish(mut self) -> Result<W, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.item.clear();
        self.item.extend_from_slice(self.group.closing().as_bytes());
        self.emit().await?;
        self.group.close();
        self.sink.flush().await.map_err(WriteError::Io)?;
        Ok(self.sink)
    }

    /// Encode one statement and record it as the open one.
    ///
    /// Recording before the sink has the bytes is safe: an interrupted or
    /// failed [`Self::emit`] stops the writer. It leaves nothing borrowed to
    /// hold while the sink is awaited.
    #[inline(always)]
    fn stage_statement(
        &mut self,
        syntax: NameSyntax,
        graph: &GraphView<'_>,
        triple: &TripleView<'_>,
    ) -> Result<(), WriteError> {
        let graph_node = NodeRef::graph(graph);
        let subject = NodeRef::subject(&triple.subject);
        let predicate = triple.predicate;
        let join = self.group.join(graph_node, subject, predicate.as_str());
        let lead = match join {
            Join::Fresh => self.group.closing(),
            Join::Object | Join::Predicate | Join::Subject => join.separator(),
        };
        let mut encoder = self.encoder(syntax, lead)?;
        match join {
            Join::Object => {}
            Join::Predicate => {
                encoder.predicate(predicate)?;
                encoder.push_byte(b' ')?;
            }
            Join::Subject | Join::Fresh => {
                if join == Join::Fresh {
                    encoder.graph(graph)?;
                    if graph_node.is_some() {
                        encoder.push("{ ")?;
                    }
                }
                encoder.subject(&triple.subject)?;
                encoder.push_byte(b' ')?;
                encoder.predicate(predicate)?;
                encoder.push_byte(b' ')?;
            }
        }
        encoder.object(&triple.object, Self::NESTING)?;
        self.group
            .record(join, graph_node, subject, predicate.as_str());
        Ok(())
    }

    /// Start an item with the version announcement before the first item,
    /// then `lead`: the text that ends or continues the open statement.
    fn encoder(&mut self, syntax: NameSyntax, lead: &str) -> Result<Encoder<'_>, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.item.clear();
        let mut encoder = Encoder {
            scope: &self.scope,
            prefixes: &self.prefixes,
            namespaces: match syntax {
                NameSyntax::TriG => &mut self.trig_namespaces,
                _ => &mut self.namespaces,
            },
            version: self.version,
            literals: self.literals,
            labels: self.labels,
            limit: self.limits.item_bytes.get(),
            output: &mut self.item,
        };
        if !self.started && self.version == RdfVersion::V12 {
            encoder.push("VERSION \"1.2\"\n")?;
        }
        encoder.push(lead)?;
        Ok(encoder)
    }

    async fn emit(&mut self) -> Result<(), WriteError> {
        self.stopped = true;
        self.sink
            .write_all(&self.item)
            .await
            .map_err(WriteError::Io)?;
        self.stopped = false;
        self.started = true;
        Ok(())
    }
}
