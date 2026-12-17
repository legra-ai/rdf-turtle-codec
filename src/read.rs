use std::{fmt, io, num::NonZeroUsize};

use iri_namespace::{ExpansionError, NameSyntax, PrefixLabel, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, BlankNodeId, DatasetItem, GraphName, LanguageTag, Literal, Quad, Subject, Term,
    Triple,
};
use rdf_winnow::pn::{is_pn_chars, is_pn_chars_u};
use rdf_winnow::{Input, LangDirection, NumericKind, boolean_literal, lang_tag, numeric_literal};
use tokio::io::AsyncRead;

use crate::{
    RdfVersion,
    read_lexer::{Lexer, Token},
    read_vocabulary::{BuiltinIri, Vocabulary},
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

    fn open_graph(&mut self, graph: GraphName) -> Result<DatasetItem, ReadError> {
        if self.syntax != Syntax::TriG || self.graph.is_some() {
            return Err(ReadError::Syntax("top-level TriG graph block"));
        }
        self.graph = Some(graph.clone());
        Ok(DatasetItem::Graph(graph))
    }

    /// Build the statement item and act on the separator after it. A
    /// separator that continues a list only records what the next pull
    /// resumes, so no lookahead is needed here.
    fn quad(
        &mut self,
        subject: Subject,
        predicate: Iri<String>,
        object: Term,
        separator: Token,
    ) -> Result<DatasetItem, ReadError> {
        let graph = self.graph.clone().unwrap_or(GraphName::Default);
        let base = Triple::new(subject, predicate, object);
        if matches!(separator, Token::Symbol(b'~' | b'{')) {
            if self.version != RdfVersion::V12 {
                return Err(ReadError::Unsupported("annotation in RDF 1.1"));
            }
            self.lookahead = Some(separator);
            self.next = Some(Continuation::Annotation(base.clone(), None));
        } else {
            self.finish_statement(base.subject(), base.predicate(), separator)?;
        }
        Ok(DatasetItem::Quad(Quad::new(base, graph)))
    }

    fn finish_statement(
        &mut self,
        subject: &Subject,
        predicate: &Iri<String>,
        separator: Token,
    ) -> Result<(), ReadError> {
        match separator {
            Token::Symbol(b',') => {
                self.next = Some(Continuation::Object(subject.clone(), predicate.clone()));
            }
            Token::Symbol(b';') => self.next = Some(Continuation::PredicateList(subject.clone())),
            terminator => self.end_statement(terminator)?,
        }
        Ok(())
    }

    fn end_statement(&mut self, terminator: Token) -> Result<(), ReadError> {
        match terminator {
            Token::Symbol(b'.') if self.frames.is_empty() => {}
            Token::Symbol(b'}') if self.frames.is_empty() && self.graph.is_some() => {
                self.graph = None;
            }
            Token::Symbol(b']') => self.close_property_list()?,
            Token::AnnotationClose => {
                let Some(Frame::Annotation(base)) = self.frames.pop() else {
                    return Err(ReadError::Syntax("annotation before closing delimiter"));
                };
                self.next = Some(Continuation::Annotation(base, None));
            }
            _ => return Err(ReadError::Syntax("statement or list separator")),
        }
        Ok(())
    }

    /// After `;`: skip repeated semicolons, then either end the statement
    /// or read the next predicate. Returns `None` when the statement ended.
    async fn predicate_list(&mut self) -> Result<Option<Iri<String>>, ReadError> {
        while matches!(self.peek().await?, Token::Symbol(b';')) {
            self.take().await?;
        }
        match self.peek().await? {
            Token::Symbol(b'.' | b'}' | b']') | Token::AnnotationClose => {
                let terminator = self.take().await?;
                self.end_statement(terminator)?;
                Ok(None)
            }
            Token::End => Err(ReadError::Syntax("statement or list separator")),
            _ => self.predicate().await.map(Some),
        }
    }

    async fn annotation(
        &mut self,
        base: Triple,
        previous: Option<Subject>,
    ) -> Result<Option<DatasetItem>, ReadError> {
        match self.take().await? {
            Token::Symbol(b'~') => {
                let reifier = if matches!(
                    self.peek().await?,
                    Token::Iri(_) | Token::Word(_) | Token::AnonymousBlank
                ) {
                    let token = self.take().await?;
                    self.subject(token)?
                } else {
                    Subject::BlankNode(self.anonymous_blank()?)
                };
                let item = self.annotation_link(&base, reifier.clone())?;
                self.next = Some(Continuation::Annotation(base, Some(reifier)));
                Ok(Some(item))
            }
            Token::Symbol(b'{') => {
                if self.frames.len() == Self::MAX_NESTING_DEPTH {
                    return Err(ReadError::NestingLimit {
                        limit: Self::MAX_NESTING_DEPTH,
                    });
                }
                self.lexer.annotation_open_suffix().await?;
                let (reifier, link) = if let Some(reifier) = previous {
                    (reifier, None)
                } else {
                    let reifier = Subject::BlankNode(self.anonymous_blank()?);
                    let link = self.annotation_link(&base, reifier.clone())?;
                    (reifier, Some(link))
                };
                self.frames.push(Frame::Annotation(base));
                self.next = Some(Continuation::Predicate(reifier));
                Ok(link)
            }
            separator => {
                self.finish_statement(base.subject(), base.predicate(), separator)?;
                Ok(None)
            }
        }
    }

    fn annotation_link(&self, base: &Triple, reifier: Subject) -> Result<DatasetItem, ReadError> {
        let mut depth = self.frames.len();
        let mut triple = base;
        loop {
            if depth == Self::MAX_NESTING_DEPTH {
                return Err(ReadError::NestingLimit {
                    limit: Self::MAX_NESTING_DEPTH,
                });
            }
            depth += 1;
            match triple.object() {
                Term::Triple(inner) => triple = inner,
                _ => break,
            }
        }
        let reifies = self.builtin_iri(BuiltinIri::Reifies)?;
        Ok(self.list_item(reifier, reifies, Term::triple(base.clone())))
    }

    async fn start_nested(&mut self, open: u8, parent: NestedParent) -> Result<(), ReadError> {
        if self.frames.len() == Self::MAX_NESTING_DEPTH {
            return Err(ReadError::NestingLimit {
                limit: Self::MAX_NESTING_DEPTH,
            });
        }
        if open == b'[' {
            let blank = self.anonymous_blank()?;
            self.next = Some(Continuation::Predicate(Subject::BlankNode(blank.clone())));
            self.frames.push(Frame::PropertyList { blank, parent });
        } else if self.peek_token(true).await? == &Token::Symbol(b')') {
            self.take().await?;
            let nil = self.builtin_iri(BuiltinIri::Nil)?;
            self.next = Some(Continuation::ReturnValue(parent, Subject::Iri(nil)));
        } else {
            let cell = self.anonymous_blank()?;
            self.next = Some(Continuation::CollectionMember);
            self.frames.push(Frame::Collection {
                head: cell.clone(),
                cell,
                parent,
            });
        }
        Ok(())
    }

    fn close_property_list(&mut self) -> Result<(), ReadError> {
        let Some(Frame::PropertyList { blank, parent }) = self.frames.pop() else {
            return Err(ReadError::Syntax("property list before closing bracket"));
        };
        self.next = Some(Continuation::ReturnValue(parent, Subject::BlankNode(blank)));
        Ok(())
    }

    async fn end_standalone_property_list(&mut self) -> Result<bool, ReadError> {
        let in_graph = self.graph.is_some();
        match self.peek().await? {
            Token::Symbol(b'.') => {}
            Token::Symbol(b'}') if in_graph => self.graph = None,
            _ => return Ok(false),
        }
        self.take().await?;
        Ok(true)
    }

    fn collection_first(&mut self, value: Term) -> Result<DatasetItem, ReadError> {
        let Some(Frame::Collection { cell, .. }) = self.frames.last() else {
            return Err(ReadError::Syntax("collection member context"));
        };
        let predicate = self.builtin_iri(BuiltinIri::First)?;
        let subject = Subject::BlankNode(cell.clone());
        self.next = Some(Continuation::CollectionRest);
        Ok(self.list_item(subject, predicate, value))
    }

    async fn collection_rest(&mut self) -> Result<DatasetItem, ReadError> {
        let predicate = self.builtin_iri(BuiltinIri::Rest)?;
        let (cell, rest) = match self.peek_token(true).await? {
            Token::Symbol(b')') => {
                self.take().await?;
                let Some(Frame::Collection { head, cell, parent }) = self.frames.pop() else {
                    return Err(ReadError::Syntax("collection before closing parenthesis"));
                };
                let nil = self.builtin_iri(BuiltinIri::Nil)?;
                self.next = Some(Continuation::ReturnValue(parent, Subject::BlankNode(head)));
                (cell, Term::Iri(nil))
            }
            Token::Iri(_)
            | Token::Word(_)
            | Token::String(_)
            | Token::LongString(_)
            | Token::AnonymousBlank
            | Token::TripleOpen
            | Token::ReifiedOpen
            | Token::Symbol(b'[' | b'(') => {
                let next = self.anonymous_blank()?;
                let Some(Frame::Collection { cell, .. }) = self.frames.last_mut() else {
                    return Err(ReadError::Syntax("collection continuation"));
                };
                self.next = Some(Continuation::CollectionMember);
                (std::mem::replace(cell, next.clone()), Term::BlankNode(next))
            }
            _ => {
                return Err(ReadError::Syntax(
                    "collection member or closing parenthesis",
                ));
            }
        };
        Ok(self.list_item(Subject::BlankNode(cell), predicate, rest))
    }

    fn list_item(&self, subject: Subject, predicate: Iri<String>, object: Term) -> DatasetItem {
        let graph = self.graph.clone().unwrap_or(GraphName::Default);
        DatasetItem::Quad(Quad::new(Triple::new(subject, predicate, object), graph))
    }

    fn builtin_iri(&self, builtin: BuiltinIri) -> Result<Iri<String>, ReadError> {
        let iri = self.vocabulary.get(builtin);
        self.check_iri_size(iri.as_str())?;
        Ok(iri.clone())
    }

    async fn predicate(&mut self) -> Result<Iri<String>, ReadError> {
        let token = self.take().await?;
        match token {
            Token::Word(word) if word == "a" => {
                self.lexer.recycle_word(word);
                self.builtin_iri(BuiltinIri::Type)
            }
            token => self.iri(token),
        }
    }

    fn subject(&mut self, token: Token) -> Result<Subject, ReadError> {
        if token == Token::AnonymousBlank {
            return self.anonymous_blank().map(Subject::BlankNode);
        }
        if let Token::Word(word) = &token
            && let Some(label) = word.strip_prefix("_:")
        {
            return self.blank(label).map(Subject::BlankNode);
        }
        self.iri(token).map(Subject::Iri)
    }

    async fn object(&mut self, token: Token) -> Result<Term, ReadError> {
        if token == Token::TripleOpen {
            return self.triple_term().await;
        }
        self.atomic_object(token).await
    }

    fn start_reified(&mut self, parent: NestedParent) -> Result<(), ReadError> {
        if self.version != RdfVersion::V12 {
            return Err(ReadError::Unsupported("reified triple in RDF 1.1"));
        }
        if self.frames.len() == Self::MAX_NESTING_DEPTH {
            return Err(ReadError::NestingLimit {
                limit: Self::MAX_NESTING_DEPTH,
            });
        }
        self.frames.push(Frame::Reified(parent));
        self.next = Some(Continuation::ReifiedSubject);
        Ok(())
    }

    async fn reified_object(&mut self, subject: Subject) -> Result<Option<DatasetItem>, ReadError> {
        let predicate = self.predicate().await?;
        let token = self.take_token(true).await?;
        if token == Token::ReifiedOpen {
            self.start_reified(NestedParent::ReifiedObject(subject, predicate))?;
            return Ok(None);
        }
        let object = self.object(token).await?;
        self.finish_reified(subject, predicate, object)
            .await
            .map(Some)
    }

    async fn finish_reified(
        &mut self,
        subject: Subject,
        predicate: Iri<String>,
        object: Term,
    ) -> Result<DatasetItem, ReadError> {
        let token = self.take().await?;
        let reifier = if token == Token::Symbol(b'~') {
            let token = self.take().await?;
            if token == Token::ReifiedClose {
                Subject::BlankNode(self.anonymous_blank()?)
            } else {
                let reifier = self.subject(token)?;
                if self.take().await? != Token::ReifiedClose {
                    return Err(ReadError::Syntax("reified triple closing delimiter"));
                }
                reifier
            }
        } else if token == Token::ReifiedClose {
            Subject::BlankNode(self.anonymous_blank()?)
        } else {
            return Err(ReadError::Syntax(
                "reifier or reified triple closing delimiter",
            ));
        };
        let reifies = self.builtin_iri(BuiltinIri::Reifies)?;
        let Some(Frame::Reified(parent)) = self.frames.pop() else {
            return Err(ReadError::Syntax("reified triple context"));
        };
        self.next = Some(Continuation::ReturnValue(parent, reifier.clone()));
        Ok(self.list_item(
            reifier,
            reifies,
            Term::triple(Triple::new(subject, predicate, object)),
        ))
    }

    async fn triple_term(&mut self) -> Result<Term, ReadError> {
        if self.version != RdfVersion::V12 {
            return Err(ReadError::Unsupported("triple term in RDF 1.1"));
        }
        let mut frames = Vec::new();
        let mut object = loop {
            if self.frames.len() + frames.len() == Self::MAX_NESTING_DEPTH {
                return Err(ReadError::NestingLimit {
                    limit: Self::MAX_NESTING_DEPTH,
                });
            }
            let token = self.take().await?;
            let subject = self.subject(token)?;
            let predicate = self.predicate().await?;
            frames.push((subject, predicate));
            let token = self.take_token(true).await?;
            if token != Token::TripleOpen {
                break self.atomic_object(token).await?;
            }
        };

        for (subject, predicate) in frames.into_iter().rev() {
            self.expect_symbol(b')').await?;
            self.lexer.triple_close_suffix().await?;
            object = Term::triple(Triple::new(subject, predicate, object));
        }
        Ok(object)
    }

    async fn atomic_object(&mut self, token: Token) -> Result<Term, ReadError> {
        match token {
            Token::String(value) | Token::LongString(value) => {
                self.literal(value).await.map(Term::Literal)
            }
            Token::AnonymousBlank => self.anonymous_blank().map(Term::BlankNode),
            Token::Word(ref word) if word.starts_with("_:") => {
                self.blank(&word[2..]).map(Term::BlankNode)
            }
            Token::Word(word) if !word.contains(':') => {
                self.shorthand_literal(word).map(Term::Literal)
            }
            token => self.iri(token).map(Term::Iri),
        }
    }

    fn shorthand_literal(&self, mut lexical: String) -> Result<Literal, ReadError> {
        // The shared parsers accept partial byte streams. Supply a delimiter
        // and require that the production consume the complete lexer token.
        lexical.push(' ');
        let datatype = {
            let mut input = Input::new(lexical.as_bytes());
            if boolean_literal(&mut input).is_ok() && &**input == b" " {
                BuiltinIri::Boolean
            } else {
                let mut input = Input::new(lexical.as_bytes());
                let numeric = numeric_literal(&mut input)
                    .map_err(|_| ReadError::Syntax("numeric or Boolean object"))?;
                if &**input != b" " {
                    return Err(ReadError::Syntax("complete numeric or Boolean object"));
                }
                match numeric.kind {
                    NumericKind::Integer => BuiltinIri::Integer,
                    NumericKind::Decimal if !numeric.raw.ends_with(b".") => BuiltinIri::Decimal,
                    NumericKind::Decimal => return Err(ReadError::Syntax("decimal fraction")),
                    NumericKind::Double => BuiltinIri::Double,
                }
            }
        };
        lexical.pop();
        let datatype = self.builtin_iri(datatype)?;
        Literal::typed(lexical, datatype).map_err(|_| ReadError::Syntax("literal datatype"))
    }

    async fn literal(&mut self, value: String) -> Result<Literal, ReadError> {
        match self.peek().await? {
            Token::Datatype => {
                self.take().await?;
                let token = self.take().await?;
                Literal::typed(value, self.iri(token)?)
                    .map_err(|_| ReadError::Syntax("literal datatype"))
            }
            Token::Word(word) if word.starts_with('@') => {
                let Token::Word(mut word) = self.take().await? else {
                    unreachable!()
                };
                word.push(' ');
                let mut input = Input::new(word.as_bytes());
                let tag = lang_tag(&mut input).map_err(|_| ReadError::Syntax("language tag"))?;
                if &**input != b" " {
                    return Err(ReadError::Syntax("complete language tag"));
                }
                let language = LanguageTag::try_new(
                    std::str::from_utf8(tag.tag)
                        .map_err(|_| ReadError::Syntax("UTF-8 language tag"))?
                        .into(),
                )
                .map_err(|_| ReadError::Syntax("language tag"))?;
                let direction = match tag.direction {
                    None => return Ok(Literal::language_tagged(value, language)),
                    Some(_) if self.version != RdfVersion::V12 => {
                        return Err(ReadError::Unsupported("directional literal in RDF 1.1"));
                    }
                    Some(LangDirection::Ltr) => BaseDirection::Ltr,
                    Some(LangDirection::Rtl) => BaseDirection::Rtl,
                };
                Ok(Literal::directional(value, language, direction))
            }
            _ => Ok(Literal::string(value)),
        }
    }

    async fn directive(&mut self, keyword: &str) -> Result<(), ReadError> {
        let Some((name, dot)) = directive(keyword) else {
            unreachable!()
        };
        match name {
            Directive::Base => {
                let Token::Iri(base) = self.take().await? else {
                    return Err(ReadError::Syntax("base IRI"));
                };
                let base = self.reference(base)?;
                self.prefixes.set_base(Some(base));
            }
            Directive::Prefix => {
                let Token::Word(prefix) = self.take().await? else {
                    return Err(ReadError::Syntax("prefix declaration"));
                };
                let label = prefix
                    .strip_suffix(':')
                    .ok_or(ReadError::Syntax("prefix colon"))
                    .map(str::to_owned)
                    .and_then(|label| {
                        PrefixLabel::try_new(label).map_err(|_| ReadError::Syntax("prefix label"))
                    })?;
                if !self.syntax.name_syntax().accepts_prefix(&label) {
                    return Err(ReadError::Syntax("prefix label"));
                }
                if self.prefixes.len() == self.limits.prefixes
                    && self.prefixes.get(label.as_str()).is_none()
                {
                    return Err(ReadError::PrefixLimit {
                        limit: self.limits.prefixes,
                    });
                }
                let Token::Iri(namespace) = self.take().await? else {
                    return Err(ReadError::Syntax("namespace IRI"));
                };
                let namespace = self.reference(namespace)?;
                // Replace policy: redeclaration never fails.
                self.prefixes
                    .declare(label, namespace)
                    .map_err(|_| ReadError::Syntax("prefix declaration"))?;
            }
            Directive::Version => {
                let Token::String(version) = self.take().await? else {
                    return Err(ReadError::Syntax("quoted version"));
                };
                // Version announcements are hints. The caller selects the
                // parser mode for the entire input.
                if self.version != RdfVersion::V12
                    || !matches!(version.as_str(), "1.1" | "1.2-basic" | "1.2")
                {
                    return Err(ReadError::Unsupported("version directive or value"));
                }
            }
        }
        if dot {
            self.expect_symbol(b'.').await?;
        }
        Ok(())
    }

    fn anonymous_blank(&mut self) -> Result<BlankNodeId, ReadError> {
        let index = self.anonymous_count;
        self.anonymous_count = index.checked_add(1).ok_or(ReadError::BlankNodeExhausted)?;
        // "[" cannot appear in BLANK_NODE_LABEL. Keep generated identities
        // in the caller's document scope without colliding with source labels.
        Ok(
            BlankNodeId::try_new(self.scope.clone(), format!("[]{index}"))
                .expect("generated label is nonempty"),
        )
    }

    fn blank(&self, label: &str) -> Result<BlankNodeId, ReadError> {
        check_name(label, |ch| is_pn_chars_u(ch) || ch.is_ascii_digit(), false)?;
        BlankNodeId::try_new(self.scope.clone(), label.into())
            .map_err(|_| ReadError::Syntax("blank node label"))
    }

    fn iri(&mut self, token: Token) -> Result<Iri<String>, ReadError> {
        match token {
            Token::Iri(reference) => self.reference(reference),
            Token::Word(word) => {
                let expanded = self
                    .prefixes
                    .expand_prefixed_name(&word, self.syntax.name_syntax())
                    .map_err(ReadError::Name);
                self.lexer.recycle_word(word);
                let expanded = expanded?;
                self.check_iri_size(expanded.as_str())?;
                Ok(expanded)
            }
            _ => Err(ReadError::Syntax("IRI")),
        }
    }

    fn reference(&self, reference: String) -> Result<Iri<String>, ReadError> {
        // Absolute references skip resolution: the common case stays one parse.
        let resolved = match Iri::parse_owned(reference) {
            Ok(iri) => iri,
            Err((_, reference)) => self
                .prefixes
                .resolve(&reference)
                .map_err(|error| match self.prefixes.base() {
                    Some(_) => ReadError::Name(error),
                    None => ReadError::Syntax("absolute IRI or defined base"),
                })?,
        };
        self.check_iri_size(resolved.as_str())?;
        Ok(resolved)
    }

    fn check_iri_size(&self, iri: &str) -> Result<(), ReadError> {
        if iri.len() > self.limits.token_bytes.get() {
            return Err(ReadError::TokenLimit {
                limit: self.limits.token_bytes.get(),
            });
        }
        Ok(())
    }

    async fn peek(&mut self) -> Result<&Token, ReadError> {
        self.peek_token(false).await
    }

    async fn peek_token(&mut self, numeric_position: bool) -> Result<&Token, ReadError> {
        if self.lookahead.is_none() {
            self.lookahead = Some(self.lexer.next(numeric_position).await?);
        }
        Ok(self.lookahead.as_ref().expect("lookahead was populated"))
    }

    async fn take(&mut self) -> Result<Token, ReadError> {
        self.take_token(false).await
    }

    async fn take_token(&mut self, numeric_position: bool) -> Result<Token, ReadError> {
        match self.lookahead.take() {
            Some(token) => Ok(token),
            None => self.lexer.next(numeric_position).await,
        }
    }

    async fn expect_symbol(&mut self, symbol: u8) -> Result<(), ReadError> {
        if self.take().await? != Token::Symbol(symbol) {
            return Err(ReadError::Syntax("required punctuation"));
        }
        Ok(())
    }
}

enum Directive {
    Prefix,
    Base,
    Version,
}

fn directive(word: &str) -> Option<(Directive, bool)> {
    match word {
        "@prefix" => Some((Directive::Prefix, true)),
        "@base" => Some((Directive::Base, true)),
        "@version" => Some((Directive::Version, true)),
        word if word.eq_ignore_ascii_case("PREFIX") => Some((Directive::Prefix, false)),
        word if word.eq_ignore_ascii_case("BASE") => Some((Directive::Base, false)),
        word if word.eq_ignore_ascii_case("VERSION") => Some((Directive::Version, false)),
        _ => None,
    }
}

fn as_object(subject: Subject) -> Term {
    match subject {
        Subject::Iri(iri) => Term::Iri(iri),
        Subject::BlankNode(blank) => Term::BlankNode(blank),
        Subject::Extension(never) => match never {},
    }
}

fn graph_name(subject: Subject) -> GraphName {
    match subject {
        Subject::Iri(iri) => GraphName::Iri(iri),
        Subject::BlankNode(blank) => GraphName::BlankNode(blank),
        Subject::Extension(never) => match never {},
    }
}

fn check_name(
    name: &str,
    start: impl FnOnce(char) -> bool,
    empty_ok: bool,
) -> Result<(), ReadError> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return if empty_ok {
            Ok(())
        } else {
            Err(ReadError::Syntax("nonempty name"))
        };
    };
    if !start(first) || name.ends_with('.') || !chars.all(|ch| is_pn_chars(ch) || ch == '.') {
        return Err(ReadError::Syntax("RDF name"));
    }
    Ok(())
}
