//! The streaming Turtle and TriG writer.

use iri_namespace::{NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax, RedeclarationPolicy};
use iri_rfc3987::Iri;
use std::num::NonZeroUsize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    LiteralStyle, RdfVersion, WriteError, WriterLimits,
    view::{DatasetItemView, GraphView, IriView, ObjectView, SubjectView, TripleView},
    write_anonymous::AnonymousNodes,
    write_encoder::Encoder,
    write_group::{Join, NodeRef, StatementGroup},
    write_labels::BlankNodeLabels,
    write_namespace::NamespaceCache,
};

mod anonymous;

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
    /// How deep anonymous nodes may nest.
    nesting: usize,
    /// How deep triple terms may nest.
    triple_nesting: usize,
    labels: BlankNodeLabels,
    prefixes: PrefixMap,
    namespaces: NamespaceCache,
    trig_namespaces: NamespaceCache,
    group: StatementGroup,
    anonymous: AnonymousNodes,
    /// The syntax of the statement that holds the open anonymous nodes.
    anonymous_syntax: NameSyntax,
    item: Vec<u8>,
    stopped: bool,
    started: bool,
    announces_version: bool,
}

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
    /// How deep anonymous nodes may nest by default: as deep as the reader
    /// accepts by default.
    pub const DEFAULT_NESTING_LIMIT: usize = 10_000;
    /// How deep triple terms may nest by default: as deep as the reader and
    /// the structural model accept.
    pub const DEFAULT_TRIPLE_NESTING_LIMIT: usize = 32;
    /// The highest limit for triple terms. They are written recursively, and
    /// this many levels fit a thread with a 2 MiB stack with room to spare.
    pub const MAX_TRIPLE_NESTING: usize = 64;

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
            nesting: Self::DEFAULT_NESTING_LIMIT,
            triple_nesting: Self::DEFAULT_TRIPLE_NESTING_LIMIT,
            labels: BlankNodeLabels::Encoded,
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            namespaces: NamespaceCache::new(NameSyntax::Turtle),
            trig_namespaces: NamespaceCache::new(NameSyntax::TriG),
            group: StatementGroup::new(),
            anonymous: AnonymousNodes::default(),
            anonymous_syntax: NameSyntax::Turtle,
            item: Vec::new(),
            stopped: false,
            started: false,
            announces_version: true,
        }
    }

    /// Choose how numbers and Booleans are written. The default is
    /// [`LiteralStyle::Shorthand`].
    #[must_use]
    pub fn with_literal_style(mut self, literals: LiteralStyle) -> Self {
        self.literals = literals;
        self
    }

    /// Allow `levels` anonymous nodes inside one another. The default is
    /// [`Self::DEFAULT_NESTING_LIMIT`]. The writer keeps one predicate for
    /// each open node.
    #[must_use]
    pub fn with_nesting_limit(mut self, levels: usize) -> Self {
        self.nesting = levels;
        self
    }

    /// Allow `levels` triple terms inside one another. The default is
    /// [`Self::DEFAULT_TRIPLE_NESTING_LIMIT`], and more than
    /// [`Self::MAX_TRIPLE_NESTING`] counts as that.
    #[must_use]
    pub fn with_triple_nesting_limit(mut self, levels: usize) -> Self {
        self.triple_nesting = levels.min(Self::MAX_TRIPLE_NESTING);
        self
    }

    /// Leave out the `VERSION "1.2"` line that starts an RDF 1.2 document.
    ///
    /// The announcement is optional in RDF 1.2, and an RDF 1.1 reader refuses
    /// it. Without it, a document that uses no RDF 1.2 term is also an RDF 1.1
    /// document.
    #[must_use]
    pub fn without_version_announcement(mut self) -> Self {
        self.announces_version = false;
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
    ///
    /// # Errors
    ///
    /// [`WriteError::OpenAnonymousNode`] while an anonymous node is open: the
    /// document is incomplete.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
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
        self.stage(
            syntax,
            graph,
            &triple.subject,
            triple.predicate,
            Some(&triple.object),
        )
    }

    /// Encode a statement with `object`, or with a new anonymous node.
    #[inline(always)]
    fn stage(
        &mut self,
        syntax: NameSyntax,
        graph: &GraphView<'_>,
        subject: &SubjectView<'_>,
        predicate: IriView<'_>,
        object: Option<&ObjectView<'_>>,
    ) -> Result<(), WriteError> {
        let graph_node = NodeRef::graph(graph);
        let subject_node = NodeRef::subject(subject);
        let join = self
            .group
            .join(graph_node, subject_node, predicate.as_str());
        let lead = match join {
            Join::Fresh => self.group.closing(),
            Join::Object | Join::Predicate | Join::Subject => join.separator(),
        };
        let nesting = self.triple_nesting;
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
                encoder.subject(subject)?;
                encoder.push_byte(b' ')?;
                encoder.predicate(predicate)?;
                encoder.push_byte(b' ')?;
            }
        }
        encoder.object_or_anonymous(object, nesting)?;
        self.group
            .record(join, graph_node, subject_node, predicate.as_str());
        Ok(())
    }

    /// Start an item with the version announcement before the first item,
    /// then `lead`: the text that ends or continues the open statement.
    fn encoder(&mut self, syntax: NameSyntax, lead: &str) -> Result<Encoder<'_>, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        let announce = !self.started && self.announces_version && self.version == RdfVersion::V12;
        let mut encoder = self.item_encoder(syntax);
        if announce {
            encoder.push("VERSION \"1.2\"\n")?;
        }
        encoder.push(lead)?;
        Ok(encoder)
    }

    /// An encoder of an empty item.
    fn item_encoder(&mut self, syntax: NameSyntax) -> Encoder<'_> {
        self.item.clear();
        Encoder {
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
        }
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
