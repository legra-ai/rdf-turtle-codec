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

mod read;
mod read_lexer;
mod read_scan;
mod read_vocabulary;
mod write;
mod write_clock;
mod write_encoder;
mod write_group;
mod write_namespace;
pub use read::{ReadError, ReadLimits, Syntax, TurtleReader};
pub use write::TurtleWriter;
