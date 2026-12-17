use std::{fmt, io, num::NonZeroUsize};

use iri_namespace::{ExpansionError, NameSyntax, PrefixMap};
use iri_rfc3987::Iri;

/// The next token, taken without creating a future when it is buffered.
macro_rules! take_token {
    ($reader:expr, $numeric:expr) => {
        match $reader.take_ready($numeric) {
            Some(token) => token,
            None => $reader.take_token($numeric).await?,
        }
    };
}

/// The next token, peeked without creating a future when it is buffered.
macro_rules! peek_token {
    ($reader:expr, $numeric:expr) => {{
        if $reader.peek_ready($numeric).is_none() {
            $reader.peek_token($numeric).await?;
        }
        $reader.lookahead.as_ref().expect("lookahead was populated")
    }};
}

mod emitted;
mod item;
mod names;
mod owned;
mod pull;
mod statement;
mod terms;

use emitted::Emitted;

use crate::{
    RdfVersion,
    read_iris::IriMemory,
    read_lexer::{Lexer, Token},
    read_store::{LanguageTags, TermId, TermStore},
    read_vocabulary::Vocabulary,
};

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
    /// A prefixed name or relative IRI reference that does not expand.
    Name(ExpansionError),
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

/// What the next pull resumes with. Terms are held in the reader's
/// [`TermStore`]; every [`TermId`] here is one holder.
enum Continuation {
    /// An annotated statement's triple and the reifier read so far.
    Annotation([TermId; 3], Option<TermId>),
    Predicate(TermId),
    /// A predicate after `;`, where the statement may also end.
    PredicateList(TermId),
    Object(TermId, TermId),
    ReturnValue(NestedParent, TermId),
    CollectionMember,
    CollectionRest,
    ReifiedSubject,
}

enum NestedParent {
    Subject { optional_predicates: bool },
    Object(TermId, TermId),
    CollectionMember,
    ReifiedSubject,
    ReifiedObject(TermId, TermId),
}

enum Frame {
    Annotation([TermId; 3]),
    Reified(NestedParent),
    PropertyList {
        blank: TermId,
        parent: NestedParent,
    },
    Collection {
        head: TermId,
        cell: TermId,
        parent: NestedParent,
    },
}

/// Pull RDF items from a bounded UTF-8 Turtle or TriG subset.
///
/// Each pull emits one quad or graph declaration. The reader retains a
/// subject and predicate while continuing a list and one frame per nested
/// property list or collection. List triples are emitted as they are parsed
/// before the enclosing triple. Quoted terms stay embedded in their object
/// position. Provide different blank node scopes for
/// independent documents. An error or cancelling a pull stops the reader.
///
/// [`TurtleReader::lend_item`] lends each item from the reader's recycled
/// term buffers, so a document is read without allocating per term;
/// [`TurtleReader::next_item`] returns an owned copy.
pub struct TurtleReader<R> {
    lexer: Lexer<R>,
    syntax: Syntax,
    version: RdfVersion,
    scope: Iri<String>,
    anonymous_count: u64,
    limits: ReadLimits,
    prefixes: PrefixMap,
    /// The open TriG graph block: `None` outside one, `Some(None)` for the
    /// default graph.
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    // bounded: at most `MAX_NESTING_DEPTH` frames.
    frames: Vec<Frame>,
    lookahead: Option<Token>,
    vocabulary: Vocabulary,
    store: TermStore,
    iris: IriMemory,
    tags: LanguageTags,
    /// The item lent by the last pull, released by the next.
    emitted: Option<Emitted>,
    stopped: bool,
}
