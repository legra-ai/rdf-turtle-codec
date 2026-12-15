use std::{collections::BTreeMap, fmt, io, num::NonZeroUsize};

use iri_rfc3987::{Iri, IriRef};
use rdf_structural_model::{
    BaseDirection, BlankNodeId, DatasetItem, GraphName, LanguageTag, Literal, Quad, Subject, Term,
    Triple,
};
use rdf_winnow::pn::{is_pn_chars, is_pn_chars_base, is_pn_chars_u};
use rdf_winnow::{
    Input, LangDirection, NumericKind, boolean_literal, lang_tag, numeric_literal, pn_local,
};
use tokio::io::AsyncRead;

use crate::{
    RdfVersion,
    read_lexer::{Lexer, Token},
};

/// The document grammar accepted by a reader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syntax {
    Turtle,
    TriG,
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
    Unsupported(&'static str),
    TokenLimit { limit: usize },
    PrefixLimit { limit: usize },
    PropertyListDepth { limit: usize },
    BlankNodeExhausted,
    Stopped,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "RDF input failed: {error}"),
            Self::Syntax(expected) => write!(f, "expected {expected}"),
            Self::Unsupported(feature) => {
                write!(f, "unsupported Turtle or TriG feature: {feature}")
            }
            Self::TokenLimit { limit } => write!(f, "token or resolved IRI exceeds {limit} bytes"),
            Self::PrefixLimit { limit } => write!(f, "prefix count exceeds {limit}"),
            Self::PropertyListDepth { limit } => write!(f, "property list nesting exceeds {limit}"),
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
            _ => None,
        }
    }
}

enum Continuation {
    Predicate(Subject),
    Object(Subject, Iri<String>),
    ClosedSubjectList(BlankNodeId),
    ClosedObjectList(Subject, Iri<String>, BlankNodeId),
}

enum PropertyListParent {
    Subject,
    Object(Subject, Iri<String>),
}

struct PropertyList {
    blank: BlankNodeId,
    parent: PropertyListParent,
}

/// Pull RDF items from a bounded UTF-8 Turtle or TriG subset.
///
/// Each pull emits one quad or graph declaration. The reader retains a
/// subject and predicate while continuing a list and one parent context per
/// nested property list. Property-list triples are emitted as they are parsed,
/// before the enclosing triple. Provide different blank node scopes for
/// independent documents. An error or cancelling a pull stops the reader.
pub struct TurtleReader<R> {
    lexer: Lexer<R>,
    syntax: Syntax,
    version: RdfVersion,
    scope: Iri<String>,
    anonymous_count: u64,
    limits: ReadLimits,
    base: Option<Iri<String>>,
    prefixes: BTreeMap<String, Iri<String>>,
    graph: Option<GraphName>,
    next: Option<Continuation>,
    property_lists: Vec<PropertyList>,
    lookahead: Option<Token>,
    stopped: bool,
}

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub const READ_AHEAD_BYTES: usize = 8192;
    /// Maximum simultaneous nonempty blank-node property lists.
    pub const MAX_PROPERTY_LIST_DEPTH: usize = 32;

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
            base: None,
            prefixes: BTreeMap::new(),
            graph: None,
            next: None,
            property_lists: Vec::new(),
            lookahead: None,
            stopped: false,
        }
    }

    /// Set the base supplied by document retrieval before reading.
    pub fn with_base(mut self, base: Iri<String>) -> Result<Self, ReadError> {
        self.check_iri_size(base.as_str())?;
        self.base = Some(base);
        Ok(self)
    }

    /// Return the next item. Only `None` confirms successful EOF.
    pub async fn next_item(&mut self) -> Result<Option<DatasetItem>, ReadError> {
        if self.stopped {
            return Err(ReadError::Stopped);
        }
        self.stopped = true;
        let item = self.parse_item().await?;
        self.stopped = false;
        Ok(item)
    }

    async fn parse_item(&mut self) -> Result<Option<DatasetItem>, ReadError> {
        loop {
            if let Some(next) = self.next.take() {
                let in_graph = self.graph.is_some();
                let (subject, predicate) = match next {
                    Continuation::Predicate(subject) => (subject, self.predicate().await?),
                    Continuation::Object(subject, predicate) => (subject, predicate),
                    Continuation::ClosedObjectList(subject, predicate, blank) => {
                        return self
                            .quad(subject, predicate, Term::BlankNode(blank))
                            .await
                            .map(Some);
                    }
                    Continuation::ClosedSubjectList(blank) => match self.peek().await? {
                        Token::Symbol(b'.') => {
                            self.take().await?;
                            continue;
                        }
                        Token::Symbol(b'}') if in_graph => {
                            self.take().await?;
                            self.graph = None;
                            continue;
                        }
                        _ => (Subject::BlankNode(blank), self.predicate().await?),
                    },
                };
                let object = self.take_token(true).await?;
                if object == Token::Symbol(b'[') {
                    self.start_property_list(PropertyListParent::Object(subject, predicate))?;
                    continue;
                }
                let object = self.object(object).await?;
                return self.quad(subject, predicate, object).await.map(Some);
            }

            let token = self.take().await?;
            match token {
                Token::End if self.graph.is_none() => return Ok(None),
                Token::End => return Err(ReadError::Syntax("closing graph brace")),
                Token::Symbol(b'}') if self.graph.is_some() => {
                    self.graph = None;
                }
                Token::Symbol(b'{') => return self.open_graph(GraphName::Default).map(Some),
                Token::Symbol(b'[') => self.start_property_list(PropertyListParent::Subject)?,
                Token::Word(keyword) if keyword.eq_ignore_ascii_case("GRAPH") => {
                    let label = self.take().await?;
                    let graph = graph_name(self.subject(label)?);
                    self.expect_symbol(b'{').await?;
                    return self.open_graph(graph).map(Some);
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
                        return self.open_graph(graph_name(subject)).map(Some);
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

    async fn quad(
        &mut self,
        subject: Subject,
        predicate: Iri<String>,
        object: Term,
    ) -> Result<DatasetItem, ReadError> {
        let graph = self.graph.clone().unwrap_or(GraphName::Default);
        let separator = self.take().await?;
        let separator = if separator == Token::Symbol(b';') {
            while self.peek().await? == &Token::Symbol(b';') {
                self.take().await?;
            }
            if matches!(self.peek().await?, Token::Symbol(b'.' | b'}' | b']')) {
                self.take().await?
            } else {
                separator
            }
        } else {
            separator
        };
        match separator {
            Token::Symbol(b'.') if self.property_lists.is_empty() => {}
            Token::Symbol(b'}') if self.property_lists.is_empty() && self.graph.is_some() => {
                self.graph = None;
            }
            Token::Symbol(b']') => self.close_property_list()?,
            Token::Symbol(b',') => {
                self.next = Some(Continuation::Object(subject.clone(), predicate.clone()))
            }
            Token::Symbol(b';') if self.peek().await? != &Token::End => {
                self.next = Some(Continuation::Predicate(subject.clone()));
            }
            _ => return Err(ReadError::Syntax("statement or list separator")),
        }
        Ok(DatasetItem::Quad(Quad::new(
            Triple::new(subject, predicate, object),
            graph,
        )))
    }

    fn start_property_list(&mut self, parent: PropertyListParent) -> Result<(), ReadError> {
        if self.property_lists.len() == Self::MAX_PROPERTY_LIST_DEPTH {
            return Err(ReadError::PropertyListDepth {
                limit: Self::MAX_PROPERTY_LIST_DEPTH,
            });
        }
        let blank = self.anonymous_blank()?;
        self.next = Some(Continuation::Predicate(Subject::BlankNode(blank.clone())));
        self.property_lists.push(PropertyList { blank, parent });
        Ok(())
    }

    fn close_property_list(&mut self) -> Result<(), ReadError> {
        let Some(PropertyList { blank, parent }) = self.property_lists.pop() else {
            return Err(ReadError::Syntax("property list before closing bracket"));
        };
        self.next = Some(match parent {
            PropertyListParent::Subject => Continuation::ClosedSubjectList(blank),
            PropertyListParent::Object(subject, predicate) => {
                Continuation::ClosedObjectList(subject, predicate, blank)
            }
        });
        Ok(())
    }

    async fn predicate(&mut self) -> Result<Iri<String>, ReadError> {
        let token = self.take().await?;
        if matches!(&token, Token::Word(word) if word == "a") {
            const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
            self.check_iri_size(RDF_TYPE)?;
            return Iri::parse_owned(RDF_TYPE.into())
                .map_err(|_| ReadError::Syntax("RDF type IRI"));
        }
        self.iri(token)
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
                "http://www.w3.org/2001/XMLSchema#boolean"
            } else {
                let mut input = Input::new(lexical.as_bytes());
                let numeric = numeric_literal(&mut input)
                    .map_err(|_| ReadError::Syntax("numeric or Boolean object"))?;
                if &**input != b" " {
                    return Err(ReadError::Syntax("complete numeric or Boolean object"));
                }
                match numeric.kind {
                    NumericKind::Integer => "http://www.w3.org/2001/XMLSchema#integer",
                    NumericKind::Decimal if !numeric.raw.ends_with(b".") => {
                        "http://www.w3.org/2001/XMLSchema#decimal"
                    }
                    NumericKind::Decimal => return Err(ReadError::Syntax("decimal fraction")),
                    NumericKind::Double => "http://www.w3.org/2001/XMLSchema#double",
                }
            }
        };
        lexical.pop();
        self.check_iri_size(datatype)?;
        let datatype = Iri::parse_owned(datatype.to_owned())
            .map_err(|_| ReadError::Syntax("XSD datatype IRI"))?;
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
                self.base = Some(self.reference(base)?);
            }
            Directive::Prefix => {
                let Token::Word(prefix) = self.take().await? else {
                    return Err(ReadError::Syntax("prefix declaration"));
                };
                let prefix = prefix
                    .strip_suffix(':')
                    .ok_or(ReadError::Syntax("prefix colon"))?;
                check_name(prefix, is_pn_chars_base, true)?;
                if self.prefixes.len() == self.limits.prefixes
                    && !self.prefixes.contains_key(prefix)
                {
                    return Err(ReadError::PrefixLimit {
                        limit: self.limits.prefixes,
                    });
                }
                let Token::Iri(namespace) = self.take().await? else {
                    return Err(ReadError::Syntax("namespace IRI"));
                };
                let namespace = self.reference(namespace)?;
                self.prefixes.insert(prefix.into(), namespace);
            }
            Directive::Version => {
                let Token::String(version) = self.take().await? else {
                    return Err(ReadError::Syntax("quoted version"));
                };
                if self.version != RdfVersion::V12 || !matches!(version.as_str(), "1.1" | "1.2") {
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

    fn iri(&self, token: Token) -> Result<Iri<String>, ReadError> {
        match token {
            Token::Iri(reference) => self.reference(reference),
            Token::Word(word) => {
                let (prefix, local) = word
                    .split_once(':')
                    .ok_or(ReadError::Syntax("prefixed IRI"))?;
                let namespace = self
                    .prefixes
                    .get(prefix)
                    .ok_or(ReadError::Syntax("declared prefix"))?;
                if !local.is_empty() {
                    let mut terminated = String::with_capacity(local.len() + 1);
                    terminated.push_str(local);
                    terminated.push(' ');
                    let mut input = Input::new(terminated.as_bytes());
                    pn_local(&mut input).map_err(|_| ReadError::Syntax("prefixed local name"))?;
                    if &**input != b" " {
                        return Err(ReadError::Syntax("complete prefixed local name"));
                    }
                }
                // PN_LOCAL validation guarantees each backslash introduces one
                // punctuation escape. Percent escapes remain part of the IRI.
                let escapes = local.bytes().filter(|&byte| byte == b'\\').count();
                let size = namespace
                    .as_str()
                    .len()
                    .saturating_add(local.len() - escapes);
                if size > self.limits.token_bytes.get() {
                    return Err(ReadError::TokenLimit {
                        limit: self.limits.token_bytes.get(),
                    });
                }
                let mut expanded = String::with_capacity(size);
                expanded.push_str(namespace.as_str());
                expanded.extend(local.chars().filter(|&ch| ch != '\\'));
                Iri::parse_owned(expanded).map_err(|_| ReadError::Syntax("expanded absolute IRI"))
            }
            _ => Err(ReadError::Syntax("IRI")),
        }
    }

    fn reference(&self, reference: String) -> Result<Iri<String>, ReadError> {
        let resolved = match Iri::parse_owned(reference) {
            Ok(iri) => iri,
            Err((_, reference)) => {
                let base = self
                    .base
                    .as_ref()
                    .ok_or(ReadError::Syntax("absolute IRI or defined base"))?;
                IriRef::parse(&reference)
                    .map_err(|_| ReadError::Syntax("IRI reference"))?
                    .resolve_against(base)
                    .map_err(|_| ReadError::Syntax("resolvable IRI reference"))?
            }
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
        if self.lookahead.is_none() {
            self.lookahead = Some(self.lexer.next(false).await?);
        }
        Ok(self.lookahead.as_ref().expect("lookahead was populated"))
    }

    async fn take(&mut self) -> Result<Token, ReadError> {
        self.take_token(false).await
    }

    async fn take_token(&mut self, leading_decimal: bool) -> Result<Token, ReadError> {
        match self.lookahead.take() {
            Some(token) => Ok(token),
            None => self.lexer.next(leading_decimal).await,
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
