//! Bounded Turtle and TriG serialization.

use std::{collections::BTreeMap, fmt, io, num::NonZeroUsize};

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, LiteralFacets, Subject, Term, Triple,
};
use rdf_winnow::pn::is_pn_chars_base;
use tokio::io::{AsyncWrite, AsyncWriteExt};

/// The RDF features permitted in the output document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RdfVersion {
    V11,
    V12,
}

/// Bounds for one encoded item and the retained prefix table.
#[derive(Clone, Copy, Debug)]
pub struct WriterLimits {
    pub item_bytes: NonZeroUsize,
    pub prefixes: usize,
}

/// A statement or output failure.
#[derive(Debug)]
pub enum WriteError {
    Limit { limit: usize },
    PrefixLimit { limit: usize },
    InvalidPrefix,
    ForeignBlankScope,
    RequiresRdf12,
    NestingLimit,
    Io(io::Error),
    Stopped,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit { limit } => write!(f, "serialized item exceeds {limit} bytes"),
            Self::PrefixLimit { limit } => write!(f, "writer exceeds {limit} prefix bindings"),
            Self::InvalidPrefix => f.write_str("invalid Turtle prefix label"),
            Self::ForeignBlankScope => {
                f.write_str("blank node belongs to a different document scope")
            }
            Self::RequiresRdf12 => f.write_str("this term requires RDF 1.2"),
            Self::NestingLimit => f.write_str("triple term nesting exceeds 32"),
            Self::Io(error) => write!(f, "RDF output failed: {error}"),
            Self::Stopped => f.write_str("writer stopped after an interrupted output operation"),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// Writes independent statements without sorting or grouping the input.
///
/// Each operation preflights at most one serialized item before touching the
/// sink. An interrupted or failed write can leave incomplete output and stops
/// the writer. A validation error emits no bytes for the rejected item.
pub struct TurtleWriter<W> {
    sink: W,
    scope: Iri<String>,
    version: RdfVersion,
    limits: WriterLimits,
    prefixes: BTreeMap<String, Iri<String>>,
    stopped: bool,
    started: bool,
}

impl<W: AsyncWrite + Unpin> TurtleWriter<W> {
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
            prefixes: BTreeMap::new(),
            stopped: false,
            started: false,
        }
    }

    /// Write a prefix declaration before using its binding in later items.
    ///
    /// The label omits the colon. An empty label sets the default prefix.
    /// Redeclaring a label replaces the mapping after a successful write.
    pub async fn write_prefix(
        &mut self,
        prefix: &str,
        namespace: &Iri<String>,
    ) -> Result<(), WriteError> {
        let mut encoder = self.encoder()?;
        let limit = self.limits.prefixes;
        if self.prefixes.len() == limit && !self.prefixes.contains_key(prefix) {
            return Err(WriteError::PrefixLimit { limit });
        }
        encoder.push("PREFIX ")?;
        encoder.push(prefix)?;
        self::read::check_name(prefix, is_pn_chars_base, true)
            .map_err(|_| WriteError::InvalidPrefix)?;
        encoder.push(": ")?;
        encoder.absolute_iri(namespace)?;
        encoder.push("\n")?;
        self.emit(encoder.output).await?;
        self.prefixes.insert(prefix.to_owned(), namespace.clone());
        Ok(())
    }

    /// Write one Turtle statement. This also works for the TriG default graph.
    pub async fn write_triple(&mut self, triple: &Triple) -> Result<(), WriteError> {
        let mut encoder = self.encoder()?;
        encoder.triple(triple, 32)?;
        encoder.push(" .\n")?;
        self.emit(encoder.output).await
    }

    /// Write one TriG dataset item, including a declaration for an empty graph.
    pub async fn write_dataset_item(&mut self, item: &DatasetItem) -> Result<(), WriteError> {
        let mut encoder = self.encoder()?;
        match item {
            DatasetItem::Graph(graph) => {
                encoder.graph(graph)?;
                encoder.push("{ }\n")?;
            }
            DatasetItem::Quad(quad) if matches!(quad.graph(), GraphName::Default) => {
                encoder.triple(quad.triple(), 32)?;
                encoder.push(" .\n")?;
            }
            DatasetItem::Quad(quad) => {
                encoder.graph(quad.graph())?;
                encoder.push("{ ")?;
                encoder.triple(quad.triple(), 32)?;
                encoder.push(" . }\n")?;
            }
        }
        self.emit(encoder.output).await
    }

    /// Flush and return the sink after a successful document write.
    pub async fn finish(mut self) -> Result<W, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        self.sink.flush().await.map_err(WriteError::Io)?;
        Ok(self.sink)
    }

    fn encoder(&self) -> Result<Encoder<'_>, WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        let mut encoder = Encoder {
            scope: &self.scope,
            version: self.version,
            limit: self.limits.item_bytes.get(),
            prefixes: &self.prefixes,
            output: String::new(),
        };
        if !self.started && self.version == RdfVersion::V12 {
            encoder.push("VERSION \"1.2\"\n")?;
        }
        Ok(encoder)
    }

    async fn emit(&mut self, item: String) -> Result<(), WriteError> {
        self.stopped = true;
        self.sink
            .write_all(item.as_bytes())
            .await
            .map_err(WriteError::Io)?;
        self.stopped = false;
        self.started = true;
        Ok(())
    }
}

struct Encoder<'a> {
    scope: &'a Iri<String>,
    prefixes: &'a BTreeMap<String, Iri<String>>,
    version: RdfVersion,
    limit: usize,
    output: String,
}

impl Encoder<'_> {
    fn push(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.push_str(text);
        Ok(())
    }

    fn iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        let mut shortest = iri.as_str().len().saturating_add(2);
        let mut compact = None;
        let remaining = self.limit - self.output.len();
        for (prefix, namespace) in self.prefixes {
            let Some(local) = iri.as_str().strip_prefix(namespace.as_str()) else {
                continue;
            };
            let length = prefix.len().saturating_add(1).saturating_add(local.len());
            if length <= remaining
                && length < shortest
                && !local.contains('\\')
                && self::read::check_local_name(local).is_ok()
            {
                shortest = length;
                compact = Some((prefix, local));
            }
        }
        if let Some((prefix, local)) = compact {
            self.push(prefix)?;
            self.push(":")?;
            return self.push(local);
        }
        self.absolute_iri(iri)
    }

    fn absolute_iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        self.push("<")?;
        self.push(iri.as_str())?;
        self.push(">")
    }

    fn blank(&mut self, blank: &BlankNodeId) -> Result<(), WriteError> {
        if blank.scope() != self.scope {
            return Err(WriteError::ForeignBlankScope);
        }
        self.push("_:b")?;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in blank.label().as_bytes() {
            let hex = [HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]];
            self.push(std::str::from_utf8(&hex).expect("hex digits are ASCII"))?;
        }
        Ok(())
    }

    fn graph(&mut self, graph: &GraphName) -> Result<(), WriteError> {
        match graph {
            GraphName::Default => return Ok(()),
            GraphName::Iri(iri) => {
                self.push("GRAPH ")?;
                self.iri(iri)?;
            }
            GraphName::BlankNode(blank) => {
                self.push("GRAPH ")?;
                self.blank(blank)?;
            }
            GraphName::Extension(never) => match *never {},
        }
        self.push(" ")
    }

    fn triple(&mut self, triple: &Triple, remaining: usize) -> Result<(), WriteError> {
        match triple.subject() {
            Subject::Iri(iri) => self.iri(iri)?,
            Subject::BlankNode(blank) => self.blank(blank)?,
            Subject::Extension(never) => match *never {},
        }
        self.push(" ")?;
        self.iri(triple.predicate())?;
        self.push(" ")?;
        match triple.object() {
            Term::Iri(iri) => self.iri(iri),
            Term::BlankNode(blank) => self.blank(blank),
            Term::Literal(literal) => self.literal(literal),
            Term::Triple(inner) => {
                self.require_v12()?;
                let remaining = remaining.checked_sub(1).ok_or(WriteError::NestingLimit)?;
                self.push("<<( ")?;
                self.triple(inner, remaining)?;
                self.push(" )>>")
            }
            Term::Extension(never) => match *never {},
        }
    }

    fn literal(&mut self, literal: &Literal) -> Result<(), WriteError> {
        self.push("\"")?;
        for ch in literal.lexical().chars() {
            match ch {
                '"' => self.push("\\\"")?,
                '\\' => self.push("\\\\")?,
                '\n' => self.push("\\n")?,
                '\r' => self.push("\\r")?,
                '\t' => self.push("\\t")?,
                ch if ch.is_control() => self.push(&format!("\\u{:04X}", u32::from(ch)))?,
                ch => self.push(ch.encode_utf8(&mut [0; 4]))?,
            }
        }
        self.push("\"")?;
        let metadata = literal.metadata();
        match metadata.facets() {
            LiteralFacets::None => {
                if metadata.datatype().as_str() == "http://www.w3.org/2001/XMLSchema#string" {
                    return Ok(());
                }
                self.push("^^")?;
                self.iri(metadata.datatype())
            }
            LiteralFacets::Language(language) => {
                self.push("@")?;
                self.push(language.as_str())
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                self.require_v12()?;
                self.push("@")?;
                self.push(language.as_str())?;
                self.push("--")?;
                self.push(direction.as_str())
            }
        }
    }

    fn require_v12(&self) -> Result<(), WriteError> {
        match self.version {
            RdfVersion::V11 => Err(WriteError::RequiresRdf12),
            RdfVersion::V12 => Ok(()),
        }
    }
}

mod read;
mod read_lexer;
pub use read::{ReadError, ReadLimits, Syntax, TurtleReader};
