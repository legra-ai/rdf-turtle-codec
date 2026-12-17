//! The streaming Turtle and TriG writer.

use iri_namespace::{NameSyntax, PrefixLabel, PrefixMap, PrefixSyntax, RedeclarationPolicy};
use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Triple};
use std::num::NonZeroUsize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    RdfVersion, WriteError, WriterLimits,
    write_encoder::Encoder,
    write_group::{Join, NodeRef, StatementGroup},
    write_namespace::NamespaceCache,
};

/// Writes statements in input order, without sorting.
///
/// A statement that repeats the subject (and predicate) of the one before it
/// continues it as a predicate (or object) list, and consecutive statements
/// of one named graph share a graph block. The last statement stays open
/// until the next item or [`Self::finish`] ends it.
///
/// Each operation preflights at most one serialized item, including the
/// text that ends the open statement, before touching the sink. An
/// interrupted or failed write can leave incomplete output and stops the
/// writer. A validation error emits no bytes for the rejected item.
pub struct TurtleWriter<W> {
    sink: W,
    scope: Iri<String>,
    version: RdfVersion,
    limits: WriterLimits,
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
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            namespaces: NamespaceCache::new(NameSyntax::Turtle),
            trig_namespaces: NamespaceCache::new(NameSyntax::TriG),
            group: StatementGroup::new(),
            item: Vec::new(),
            stopped: false,
            started: false,
        }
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
    pub async fn write_triple(&mut self, triple: &Triple) -> Result<(), WriteError> {
        self.write_statement(NameSyntax::Turtle, &GraphName::Default, triple)
            .await
    }

    /// Write one TriG dataset item, including a declaration for an empty graph.
    pub async fn write_dataset_item(&mut self, item: &DatasetItem) -> Result<(), WriteError> {
        match item {
            DatasetItem::Graph(graph) => {
                let closing = self.group.closing();
                let mut encoder = self.encoder(NameSyntax::TriG, closing)?;
                encoder.graph(graph)?;
                encoder.push("{ }\n")?;
                self.emit().await?;
                self.group.close();
                Ok(())
            }
            DatasetItem::Quad(quad) => {
                self.write_statement(NameSyntax::TriG, quad.graph(), quad.triple())
                    .await
            }
        }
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

    async fn write_statement(
        &mut self,
        syntax: NameSyntax,
        graph: &GraphName,
        triple: &Triple,
    ) -> Result<(), WriteError> {
        let graph_node = NodeRef::graph(graph);
        let subject = NodeRef::subject(triple.subject());
        let predicate = triple.predicate();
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
                encoder.subject(triple.subject())?;
                encoder.push_byte(b' ')?;
                encoder.predicate(predicate)?;
                encoder.push_byte(b' ')?;
            }
        }
        encoder.object(triple.object(), Self::NESTING)?;
        self.emit().await?;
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
