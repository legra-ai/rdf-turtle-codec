use std::{fmt, io, num::NonZeroUsize};

use iri_namespace::{ExpansionError, NameSyntax};
use rdf_structural_model::DocumentPosition;

mod buffers;
mod core;
mod emitted;
mod escapes;
mod lent;
pub(crate) mod lexeme;
mod ordinal;
mod owned;
mod pull;
mod scan;
mod window;

pub use self::{buffers::ReaderBuffers, lent::LentItem, ordinal::StatementOrdinal};
use self::{core::Core, emitted::Emitted, window::Window};

/// The document grammar accepted by a reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syntax {
    Turtle,
    TriG,
}

impl Syntax {
    /// The prefixed-name grammar of this document syntax.
    fn name_syntax(self) -> NameSyntax {
        match self {
            Self::Turtle => NameSyntax::Turtle,
            Self::TriG => NameSyntax::TriG,
        }
    }
}

/// Bounds on retained tokens, resolved IRIs, and prefix bindings.
#[derive(Clone, Copy, Debug)]
pub struct ReadLimits {
    pub token_bytes: NonZeroUsize,
    pub prefixes: usize,
}

/// Source, grammar, or resource failure. Each error stops the reader.
#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Syntax(&'static str),
    /// A prefixed name or IRI reference that does not expand.
    Name(ExpansionError),
    /// A valid relative IRI reference where no base is in force. Set one
    /// with [`TurtleReader::with_base`] or in the document.
    RelativeIri {
        /// The reference as the document writes it, escapes included. It has
        /// at most [`ReadLimits::token_bytes`] bytes.
        reference: Box<str>,
    },
    Unsupported(&'static str),
    TokenLimit {
        limit: usize,
    },
    PrefixLimit {
        limit: usize,
    },
    NestingLimit {
        limit: usize,
    },
    BlankNodeExhausted,
    Stopped,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "RDF input failed: {error}"),
            Self::Syntax(expected) => write!(f, "expected {expected}"),
            Self::Name(error) => write!(f, "{error}"),
            Self::RelativeIri { reference } => {
                write!(f, "relative IRI <{reference}> without a base")
            }
            Self::Unsupported(feature) => {
                write!(f, "unsupported Turtle or TriG feature: {feature}")
            }
            Self::TokenLimit { limit } => write!(f, "token or resolved IRI exceeds {limit} bytes"),
            Self::PrefixLimit { limit } => write!(f, "prefix count exceeds {limit}"),
            Self::NestingLimit { limit } => {
                write!(f, "nested RDF structures exceed {limit} levels")
            }
            Self::BlankNodeExhausted => f.write_str("anonymous blank-node identifiers exhausted"),
            Self::Stopped => {
                f.write_str("reader stopped after an unsuccessful or interrupted item")
            }
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Name(error) => Some(error),
            _ => None,
        }
    }
}

/// Pull RDF items from a bounded UTF-8 Turtle or TriG document.
///
/// Each pull emits one quad or graph declaration. The reader retains a
/// subject and predicate while continuing a list and one frame per nested
/// property list or collection. List triples are emitted as they are parsed
/// before the enclosing triple. Quoted terms stay embedded in their object
/// position. Provide different blank node scopes for independent
/// documents. An error or cancelling a pull stops the reader.
///
/// Parsing runs synchronously over the input already buffered; a pull only
/// awaits to read more, with the buffer as back-pressure.
/// [`TurtleReader::lend_item`] lends each item from the reader's recycled
/// term slots, so a document is read without allocating per term;
/// [`TurtleReader::next_item`] returns an owned copy.
pub struct TurtleReader<R> {
    source: R,
    window: Window,
    core: Core,
    /// The item lent by the last pull, released by the next.
    emitted: Option<Emitted>,
    /// Where a pull failed on the document itself.
    failed_at: Option<DocumentPosition>,
    stopped: bool,
}
