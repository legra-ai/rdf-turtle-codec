use std::{fmt, io, num::NonZeroUsize};

use iri_namespace::{ExpansionError, NameSyntax, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Subject, Triple};
use tokio::io::AsyncRead;

mod names;
mod statement;
mod terms;

use names::{as_object, directive, graph_name};

use crate::{
    RdfVersion,
    read_lexer::{Lexer, Token},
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

enum Continuation {
    Annotation(Triple, Option<Subject>),
    Predicate(Subject),
    /// A predicate after `;`, where the statement may also end.
    PredicateList(Subject),
    Object(Subject, Iri<String>),
    ReturnValue(NestedParent, Subject),
    CollectionMember,
    CollectionRest,
    ReifiedSubject,
}

enum NestedParent {
    Subject { optional_predicates: bool },
    Object(Subject, Iri<String>),
    CollectionMember,
    ReifiedSubject,
    ReifiedObject(Subject, Iri<String>),
}

enum Frame {
    Annotation(Triple),
    Reified(NestedParent),
    PropertyList {
        blank: BlankNodeId,
        parent: NestedParent,
    },
    Collection {
        head: BlankNodeId,
        cell: BlankNodeId,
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
pub struct TurtleReader<R> {
    lexer: Lexer<R>,
    syntax: Syntax,
    version: RdfVersion,
    scope: Iri<String>,
    anonymous_count: u64,
    limits: ReadLimits,
    prefixes: PrefixMap,
    graph: Option<GraphName>,
    next: Option<Continuation>,
    frames: Vec<Frame>,
    lookahead: Option<Token>,
    vocabulary: Vocabulary,
    stopped: bool,
}

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub const READ_AHEAD_BYTES: usize = 1024;
    /// Maximum combined nesting of property lists, collections and triple terms.
    pub const MAX_NESTING_DEPTH: usize = 32;

    pub fn new(
        input: R,
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
    ) -> Self {
        Self {
            lexer: Lexer::new(input, Self::READ_AHEAD_BYTES, limits.token_bytes.get()),
            syntax,
            version,
            scope,
            anonymous_count: 0,
            limits,
            // Turtle and TriG allow a later directive to rebind a label.
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            graph: None,
            next: None,
            frames: Vec::new(),
            lookahead: None,
            vocabulary: Vocabulary::new(),
            stopped: false,
        }
    }

    /// Set the base supplied by document retrieval before reading.
    pub fn with_base(mut self, base: Iri<String>) -> Result<Self, ReadError> {
        self.check_iri_size(base.as_str())?;
        self.prefixes.set_base(Some(base));
        Ok(self)
    }

    /// Return the next item. Only `None` confirms successful EOF.
    ///
    /// The reader counts as stopped from this call until the pull succeeds,
    /// so a pull that fails or is dropped before completing stops it. The
    /// returned future is the parser itself, so items are not copied
    /// through an extra layer.
    pub fn next_item(
        &mut self,
    ) -> impl Future<Output = Result<Option<DatasetItem>, ReadError>> + '_ {
        let stopped = std::mem::replace(&mut self.stopped, true);
        self.parse_item(stopped)
    }

    /// Mark a pull as successful and hand out its item.
    fn yielded(&mut self, item: Option<DatasetItem>) -> Option<DatasetItem> {
        self.stopped = false;
        item
    }

    async fn parse_item(&mut self, stopped: bool) -> Result<Option<DatasetItem>, ReadError> {
        if stopped {
            return Err(ReadError::Stopped);
        }
        loop {
            if let Some(next) = self.next.take() {
                let (subject, predicate) = match next {
                    Continuation::Annotation(base, reifier) => {
                        if let Some(item) = self.annotation(base, reifier).await? {
                            return Ok(self.yielded(Some(item)));
                        }
                        continue;
                    }
                    Continuation::Predicate(subject) => (subject, self.predicate().await?),
                    Continuation::PredicateList(subject) => match self.predicate_list().await? {
                        Some(predicate) => (subject, predicate),
                        None => continue,
                    },
                    Continuation::Object(subject, predicate) => (subject, predicate),
                    Continuation::ReturnValue(NestedParent::Object(subject, predicate), value) => {
                        let separator = self.take().await?;
                        return self
                            .quad(subject, predicate, as_object(value), separator)
                            .map(|item| self.yielded(Some(item)));
                    }
                    Continuation::ReturnValue(
                        NestedParent::Subject {
                            optional_predicates,
                        },
                        value,
                    ) => {
                        if optional_predicates && self.end_standalone_property_list().await? {
                            continue;
                        }
                        (value, self.predicate().await?)
                    }
                    Continuation::ReturnValue(NestedParent::CollectionMember, value) => {
                        return self
                            .collection_first(as_object(value))
                            .map(|item| self.yielded(Some(item)));
                    }
                    Continuation::ReifiedSubject => {
                        let token = self.take().await?;
                        if token == Token::ReifiedOpen {
                            self.start_reified(NestedParent::ReifiedSubject)?;
                            continue;
                        }
                        let subject = self.subject(token)?;
                        if let Some(item) = self.reified_object(subject).await? {
                            return Ok(self.yielded(Some(item)));
                        }
                        continue;
                    }
                    Continuation::ReturnValue(NestedParent::ReifiedSubject, subject) => {
                        if let Some(item) = self.reified_object(subject).await? {
                            return Ok(self.yielded(Some(item)));
                        }
                        continue;
                    }
                    Continuation::ReturnValue(
                        NestedParent::ReifiedObject(subject, predicate),
                        value,
                    ) => {
                        return self
                            .finish_reified(subject, predicate, as_object(value))
                            .await
                            .map(|item| self.yielded(Some(item)));
                    }
                    Continuation::CollectionMember => {
                        let member = self.take_token(true).await?;
                        if let Token::Symbol(open @ (b'[' | b'(')) = member {
                            self.start_nested(open, NestedParent::CollectionMember)
                                .await?;
                            continue;
                        }
                        if member == Token::ReifiedOpen {
                            self.start_reified(NestedParent::CollectionMember)?;
                            continue;
                        }
                        let member = self.object(member).await?;
                        return self
                            .collection_first(member)
                            .map(|item| self.yielded(Some(item)));
                    }
                    Continuation::CollectionRest => {
                        return self
                            .collection_rest()
                            .await
                            .map(|item| self.yielded(Some(item)));
                    }
                };
                let object = self.take_token(true).await?;
                if let Token::Symbol(open @ (b'[' | b'(')) = object {
                    self.start_nested(open, NestedParent::Object(subject, predicate))
                        .await?;
                    continue;
                }
                if object == Token::ReifiedOpen {
                    self.start_reified(NestedParent::Object(subject, predicate))?;
                    continue;
                }
                let object = self.object(object).await?;
                let separator = self.take().await?;
                return self
                    .quad(subject, predicate, object, separator)
                    .map(|item| self.yielded(Some(item)));
            }

            let token = self.take().await?;
            match token {
                Token::End if self.graph.is_none() => return Ok(self.yielded(None)),
                Token::End => return Err(ReadError::Syntax("closing graph brace")),
                Token::Symbol(b'}') if self.graph.is_some() => {
                    self.graph = None;
                }
                Token::Symbol(b'{') => {
                    return self
                        .open_graph(GraphName::Default)
                        .map(|item| self.yielded(Some(item)));
                }
                Token::ReifiedOpen => {
                    self.start_reified(NestedParent::Subject {
                        optional_predicates: true,
                    })?;
                }

                Token::Symbol(open @ (b'[' | b'(')) => {
                    self.start_nested(
                        open,
                        NestedParent::Subject {
                            optional_predicates: open == b'[',
                        },
                    )
                    .await?;
                }
                Token::Word(keyword) if keyword.eq_ignore_ascii_case("GRAPH") => {
                    let label = self.take().await?;
                    let graph = graph_name(self.subject(label)?);
                    self.expect_symbol(b'{').await?;
                    return self.open_graph(graph).map(|item| self.yielded(Some(item)));
                }
                Token::Word(ref keyword) if directive(keyword).is_some() => {
                    if self.graph.is_some() {
                        return Err(ReadError::Syntax("directive outside graph block"));
                    }
                    self.directive(keyword).await?;
                }
                token => {
                    let subject = self.subject(token)?;
                    if self.peek().await? == &Token::Symbol(b'{') {
                        self.take().await?;
                        return self
                            .open_graph(graph_name(subject))
                            .map(|item| self.yielded(Some(item)));
                    }
                    self.next = Some(Continuation::Predicate(subject));
                }
            }
        }
    }
}
