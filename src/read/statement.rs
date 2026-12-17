//! Statements, separators, nested property lists and collections.

use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Quad, Subject, Term, Triple};
use tokio::io::AsyncRead;

use super::{Continuation, Frame, NestedParent, ReadError, Syntax, TurtleReader};
use crate::{RdfVersion, read_lexer::Token, read_vocabulary::BuiltinIri};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub(super) fn open_graph(&mut self, graph: GraphName) -> Result<DatasetItem, ReadError> {
        if self.syntax != Syntax::TriG || self.graph.is_some() {
            return Err(ReadError::Syntax("top-level TriG graph block"));
        }
        self.graph = Some(graph.clone());
        Ok(DatasetItem::Graph(graph))
    }

    /// Build the statement item and act on the separator after it. A
    /// separator that continues a list only records what the next pull
    /// resumes, so no lookahead is needed here.
    pub(super) fn quad(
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

    pub(super) fn finish_statement(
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

    pub(super) fn end_statement(&mut self, terminator: Token) -> Result<(), ReadError> {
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
    pub(super) async fn predicate_list(&mut self) -> Result<Option<Iri<String>>, ReadError> {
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

    pub(super) async fn annotation(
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

    pub(super) fn annotation_link(
        &self,
        base: &Triple,
        reifier: Subject,
    ) -> Result<DatasetItem, ReadError> {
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

    pub(super) async fn start_nested(
        &mut self,
        open: u8,
        parent: NestedParent,
    ) -> Result<(), ReadError> {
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

    pub(super) fn close_property_list(&mut self) -> Result<(), ReadError> {
        let Some(Frame::PropertyList { blank, parent }) = self.frames.pop() else {
            return Err(ReadError::Syntax("property list before closing bracket"));
        };
        self.next = Some(Continuation::ReturnValue(parent, Subject::BlankNode(blank)));
        Ok(())
    }

    pub(super) async fn end_standalone_property_list(&mut self) -> Result<bool, ReadError> {
        let in_graph = self.graph.is_some();
        match self.peek().await? {
            Token::Symbol(b'.') => {}
            Token::Symbol(b'}') if in_graph => self.graph = None,
            _ => return Ok(false),
        }
        self.take().await?;
        Ok(true)
    }

    pub(super) fn collection_first(&mut self, value: Term) -> Result<DatasetItem, ReadError> {
        let Some(Frame::Collection { cell, .. }) = self.frames.last() else {
            return Err(ReadError::Syntax("collection member context"));
        };
        let predicate = self.builtin_iri(BuiltinIri::First)?;
        let subject = Subject::BlankNode(cell.clone());
        self.next = Some(Continuation::CollectionRest);
        Ok(self.list_item(subject, predicate, value))
    }

    pub(super) async fn collection_rest(&mut self) -> Result<DatasetItem, ReadError> {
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

    pub(super) fn list_item(
        &self,
        subject: Subject,
        predicate: Iri<String>,
        object: Term,
    ) -> DatasetItem {
        let graph = self.graph.clone().unwrap_or(GraphName::Default);
        DatasetItem::Quad(Quad::new(Triple::new(subject, predicate, object), graph))
    }
}
