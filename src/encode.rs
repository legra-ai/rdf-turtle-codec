//! The encoder: statements become Turtle or TriG in the caller's memory.

use iri_namespace::{NameSyntax, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;

use crate::{
    LiteralStyle, RdfVersion, WriteError, WriterLimits,
    view::{DatasetItemView, GraphView, TripleView},
    write_anonymous::AnonymousNodes,
    write_group::StatementGroup,
    write_labels::BlankNodeLabels,
    write_namespace::NamespaceCache,
    write_prefixes::PrefixUse,
};

mod anonymous;
mod header;
mod output;
mod prefixes;
mod statement;

pub use header::TurtleHeader;
use output::ItemOutput;

/// Encodes statements as Turtle or TriG, appended to the caller's buffer.
///
/// This is the encoder inside [`TurtleWriter`](crate::TurtleWriter), without a
/// sink: use it where a document is collected in memory. It takes the same
/// statements, has the same options, and appends the same text.
///
/// The last statement stays open, because the next one may go on with its
/// subject and predicate, or its graph. [`Self::finish`] ends it, and the
/// encoder can then start another piece of text.
///
/// # A document in pieces
///
/// Several encoders, for example one for each task, can write one document. The
/// first piece declares the prefixes, and [`Self::with_declared_prefixes`]
/// tells the other encoders about them. A finished piece is complete, so the
/// pieces make a valid document one after another, in any order behind the
/// first. Statements share their subject and predicate within a piece. Give all
/// encoders of a document the same `scope`, so that a blank node gets the same
/// label in each piece.
///
/// ```
/// use iri_namespace::{PrefixLabel, PrefixMap};
/// use iri_rfc3987::Iri;
/// use rdf_turtle_codec::{
///     IriView, ObjectView, RdfVersion, SubjectView, TripleView, TurtleEncoder, WriteError,
///     WriterLimits,
/// };
///
/// fn encoder() -> TurtleEncoder {
///     let limits = WriterLimits {
///         item_bytes: std::num::NonZeroUsize::MAX,
///         prefixes: 100,
///     };
///     TurtleEncoder::new(Iri::<String>::known("urn:scope"), RdfVersion::V11, limits)
/// }
///
/// /// What each task does with its part of the data.
/// fn piece(prefixes: &PrefixMap, subject: &str) -> Result<Vec<u8>, WriteError> {
///     let iri = IriView::new_unchecked;
///     let mut encoder = encoder().with_declared_prefixes(prefixes);
///     let mut text = Vec::new();
///     for object in ["http://example.org/x", "http://example.org/y"] {
///         let triple = TripleView::new(
///             SubjectView::Iri(iri(subject)),
///             iri("http://example.org/p"),
///             ObjectView::Iri(iri(object)),
///         );
///         encoder.encode_triple(triple, &mut text)?;
///     }
///     encoder.finish(&mut text)?;
///     Ok(text)
/// }
///
/// let label = PrefixLabel::try_new("ex".to_owned())?;
/// let namespace = Iri::<String>::known("http://example.org/");
///
/// // The header, once.
/// let mut document = Vec::new();
/// encoder().encode_prefix(&label, &namespace, &mut document)?;
///
/// let mut prefixes = PrefixMap::default();
/// prefixes.declare(label, namespace)?;
/// let pieces = std::thread::scope(|scope| {
///     ["http://example.org/a", "http://example.org/b"]
///         .map(|subject| scope.spawn(|| piece(&prefixes, subject)))
///         .map(|task| task.join().expect("the task does not panic"))
/// });
/// for piece in pieces {
///     document.extend(piece?);
/// }
/// assert_eq!(
///     String::from_utf8(document)?,
///     "PREFIX ex: <http://example.org/>\n\
///      ex:a ex:p ex:x , ex:y .\n\
///      ex:b ex:p ex:x , ex:y .\n",
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// An error leaves the caller's buffer as it was before the call, and the
/// encoder goes on without the refused item.
pub struct TurtleEncoder {
    scope: Iri<String>,
    version: RdfVersion,
    limits: WriterLimits,
    literals: LiteralStyle,
    /// How deep anonymous nodes may nest.
    nesting: usize,
    /// How deep triple terms may nest.
    triple_nesting: usize,
    labels: BlankNodeLabels,
    /// The declared prefixes and those that may be declared.
    prefixes: PrefixMap,
    prefix_use: PrefixUse,
    /// The declarations that the document starts with.
    // bounded: the prefix limit.
    opening: String,
    namespaces: NamespaceCache,
    trig_namespaces: NamespaceCache,
    group: StatementGroup,
    anonymous: AnonymousNodes,
    /// The syntax of the statement that holds the open anonymous nodes.
    anonymous_syntax: NameSyntax,
    /// Whether the document has its first item.
    started: bool,
    announces_version: bool,
}

impl TurtleEncoder {
    /// How deep anonymous nodes may nest by default: as deep as the reader
    /// accepts by default.
    pub const DEFAULT_NESTING_LIMIT: usize = 10_000;
    /// How deep triple terms may nest by default: as deep as the reader
    /// accepts by default.
    pub const DEFAULT_TRIPLE_NESTING_LIMIT: usize = 32;
    /// The highest limit for triple terms: as deep as the reader's.
    pub const MAX_TRIPLE_NESTING: usize = 128;

    /// An encoder of one document, whose own blank nodes have `scope`.
    #[must_use]
    pub fn new(scope: Iri<String>, version: RdfVersion, limits: WriterLimits) -> Self {
        Self {
            scope,
            version,
            limits,
            literals: LiteralStyle::default(),
            nesting: Self::DEFAULT_NESTING_LIMIT,
            triple_nesting: Self::DEFAULT_TRIPLE_NESTING_LIMIT,
            labels: BlankNodeLabels::Encoded,
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            prefix_use: PrefixUse::new(limits.prefixes),
            namespaces: NamespaceCache::new(NameSyntax::Turtle),
            trig_namespaces: NamespaceCache::new(NameSyntax::TriG),
            group: StatementGroup::new(),
            anonymous: AnonymousNodes::default(),
            anonymous_syntax: NameSyntax::Turtle,
            opening: String::new(),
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

    /// Append one Turtle statement. This also works for the TriG default graph.
    ///
    /// Takes a [`TripleView`] of the caller's own text, or a reference to a
    /// structural triple.
    ///
    /// # Errors
    ///
    /// The configuration cannot express the statement, or it exceeds a limit.
    #[inline(always)]
    pub fn encode_triple<'a>(
        &mut self,
        triple: impl Into<TripleView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        self.stage_statement(
            NameSyntax::Turtle,
            &GraphView::Default,
            &triple.into(),
            text,
        )
    }

    /// Append one TriG dataset item, including a declaration for an empty graph.
    ///
    /// Takes a [`DatasetItemView`] or [`QuadView`](crate::QuadView) of the
    /// caller's own text, or a reference to a structural item or quad.
    ///
    /// # Errors
    ///
    /// The configuration cannot express the item, or it exceeds a limit.
    #[inline(always)]
    pub fn encode_dataset_item<'a>(
        &mut self,
        item: impl Into<DatasetItemView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), WriteError> {
        match item.into() {
            DatasetItemView::Graph(graph) => self.empty_graph(&graph, text),
            DatasetItemView::Quad(quad) => {
                self.stage_statement(NameSyntax::TriG, &quad.graph, &quad.triple, text)
            }
        }
    }

    fn empty_graph(&mut self, graph: &GraphView<'_>, text: &mut Vec<u8>) -> Result<(), WriteError> {
        let closing = self.group.closing();
        self.prefix_use.start_item(false);
        let mut output = ItemOutput::after(text);
        let encoded = self.graph_declaration(graph, closing, &mut output);
        if self.prefix_use.needs_declarations() {
            self.defer_declarations(encoded, &mut output, |encoder, output| {
                encoder.graph_declaration(graph, closing, output)
            })?;
        } else {
            output.keep_if(encoded)?;
        }
        self.group.close();
        self.started = true;
        Ok(())
    }

    fn graph_declaration(
        &mut self,
        graph: &GraphView<'_>,
        closing: &str,
        output: &mut ItemOutput<'_>,
    ) -> Result<(), WriteError> {
        let mut encoder = self.start_item(NameSyntax::TriG, closing, output)?;
        encoder.graph(graph)?;
        encoder.push("{ }\n")
    }

    /// End the open statement and its graph block, so that the text is
    /// complete. The encoder can then start another piece, with the same
    /// prefixes.
    ///
    /// # Errors
    ///
    /// [`WriteError::OpenAnonymousNode`] while an anonymous node is open.
    pub fn finish(&mut self, text: &mut Vec<u8>) -> Result<(), WriteError> {
        if self.anonymous.is_open() {
            return Err(WriteError::OpenAnonymousNode);
        }
        text.extend_from_slice(self.group.closing().as_bytes());
        self.group.close();
        Ok(())
    }
}
