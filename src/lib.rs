//! Bounded Turtle and TriG serialization.

use std::{fmt, io, num::NonZeroUsize};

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
    Limit {
        limit: usize,
    },
    PrefixLimit {
        limit: usize,
    },
    InvalidPrefix,
    RequiresRdf12,
    NestingLimit,
    /// The writer preserves labels, and the node is not of its scope.
    BlankNodeScope,
    /// The writer preserves labels, and this one is not a Turtle label.
    BlankNodeLabel,
    /// The item cannot be written while an anonymous node is open.
    OpenAnonymousNode,
    /// No anonymous node is open.
    NoAnonymousNode,
    Io(io::Error),
    Stopped,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit { limit } => write!(f, "serialized item exceeds {limit} bytes"),
            Self::PrefixLimit { limit } => write!(f, "writer exceeds {limit} prefix bindings"),
            Self::InvalidPrefix => f.write_str("invalid Turtle prefix label"),
            Self::RequiresRdf12 => f.write_str("this term requires RDF 1.2"),
            Self::NestingLimit => {
                f.write_str("triple terms or anonymous nodes nest deeper than the writer allows")
            }
            Self::BlankNodeScope => f.write_str("blank node does not belong to the writer's scope"),
            Self::BlankNodeLabel => f.write_str("blank node label is not a Turtle label"),
            Self::OpenAnonymousNode => f.write_str("an anonymous node is still open"),
            Self::NoAnonymousNode => f.write_str("no anonymous node is open"),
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

#[cfg(feature = "document-writer")]
mod document_writer;
mod encode;
#[cfg(feature = "format")]
mod format;
mod read;
mod read_iris;
mod read_store;
mod read_vocabulary;
mod text_eq;
mod view;
mod write;
mod write_anonymous;
mod write_encoder;
mod write_group;
mod write_labels;
mod write_literal;
mod write_prefixes;
#[cfg(feature = "document-writer")]
pub use document_writer::{DocumentError, DocumentWriter, NameRole, PrefixComments, StartComments};
pub use encode::{TurtleEncoder, TurtleHeader};
#[cfg(feature = "format")]
pub use format::{TurtleFormat, TurtleTriples};
pub use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};
pub use rdf_structural_model::{BlankNodeOrigin, DatatypeOrigin, DocumentPosition};
pub use read::{
    Comments, LentItem, Nesting, ReadError, ReadLimits, ReaderBuffers, StatementOrdinal, Syntax,
    TurtleReader,
};
pub use view::{
    BlankNodeView, DatasetItemView, GraphView, IriView, LanguageView, LiteralView, NestedView,
    ObjectView, QuadView, SubjectView, TripleView,
};
pub use write::TurtleWriter;
pub use write_literal::LiteralStyle;
pub use write_prefixes::MAX_GENERATED_NAMESPACE_BYTES;
