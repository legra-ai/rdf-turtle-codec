//! Statements, separators, nested property lists and collections.

use tokio::io::AsyncRead;

use super::{Continuation, Emitted, Frame, NestedParent, ReadError, Syntax, TurtleReader};
use crate::{
    RdfVersion,
    read_lexer::Token,
    read_store::{Held, TermId},
    read_vocabulary::BuiltinIri,
};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    /// Release one holder of `id`.
    pub(super) fn release(&mut self, id: TermId) {
        self.store.release(id, &mut self.lexer.pool);
    }

    /// Add a holder of `id`.
    pub(super) fn share(&mut self, id: &TermId) -> TermId {
        self.store.share(id)
    }

    /// The open graph block's name, as a new holder.
    fn current_graph(&mut self) -> Option<TermId> {
        match &self.graph {
            Some(Some(graph)) => Some(self.store.share(graph)),
            _ => None,
        }
    }

    pub(super) fn close_graph(&mut self) {
        if let Some(Some(graph)) = self.graph.take() {
            self.release(graph);
        }
    }

    pub(super) fn open_graph(&mut self, graph: Option<TermId>) -> Result<Emitted, ReadError> {
        if self.syntax != Syntax::TriG || self.graph.is_some() {
            return Err(ReadError::Syntax("top-level TriG graph block"));
        }
        let declared = graph.as_ref().map(|graph| self.store.share(graph));
        self.graph = Some(graph);
        Ok(Emitted::Graph(declared))
    }

    /// Build the statement item and act on the separator after it. A
    /// separator that continues a list only records what the next pull
    /// resumes, so no lookahead is needed here.
    pub(super) fn quad(
        &mut self,
        subject: TermId,
        predicate: TermId,
        object: TermId,
        separator: Token,
    ) -> Result<Emitted, ReadError> {
        let graph = self.current_graph();
        if matches!(separator, Token::Symbol(b'~' | b'{')) {
            if self.version != RdfVersion::V12 {
                return Err(ReadError::Unsupported("annotation in RDF 1.1"));
            }
            self.lookahead = Some(separator);
            let base = [
                self.share(&subject),
                self.share(&predicate),
                self.share(&object),
            ];
            self.next = Some(Continuation::Annotation(base, None));
        } else {
            self.finish_statement(&subject, &predicate, separator)?;
        }
        Ok(Emitted::Quad([subject, predicate, object], graph))
    }

    pub(super) fn finish_statement(
        &mut self,
        subject: &TermId,
        predicate: &TermId,
        separator: Token,
    ) -> Result<(), ReadError> {
        match separator {
            Token::Symbol(b',') => {
                let continued = Continuation::Object(self.share(subject), self.share(predicate));
                self.next = Some(continued);
            }
            Token::Symbol(b';') => {
                self.next = Some(Continuation::PredicateList(self.share(subject)));
            }
            terminator => self.end_statement(terminator)?,
        }
        Ok(())
    }

    pub(super) fn end_statement(&mut self, terminator: Token) -> Result<(), ReadError> {
        match terminator {
            Token::Symbol(b'.') if self.frames.is_empty() => {}
            Token::Symbol(b'}') if self.frames.is_empty() && self.graph.is_some() => {
                self.close_graph();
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
    pub(super) async fn predicate_list(&mut self) -> Result<Option<TermId>, ReadError> {
        while matches!(peek_token!(self, false), Token::Symbol(b';')) {
            take_token!(self, false);
        }
        match peek_token!(self, false) {
            Token::Symbol(b'.' | b'}' | b']') | Token::AnnotationClose => {
                let terminator = take_token!(self, false);
                self.end_statement(terminator)?;
                Ok(None)
            }
            Token::End => Err(ReadError::Syntax("statement or list separator")),
            _ => self.predicate().await.map(Some),
        }
    }

    pub(super) async fn annotation(
        &mut self,
        base: [TermId; 3],
        previous: Option<TermId>,
    ) -> Result<Option<Emitted>, ReadError> {
        match take_token!(self, false) {
            Token::Symbol(b'~') => {
                if let Some(previous) = previous {
                    self.release(previous);
                }
                let reifier = if matches!(
                    peek_token!(self, false),
                    Token::Iri(_) | Token::Word(_) | Token::AnonymousBlank
                ) {
                    let token = take_token!(self, false);
                    self.subject(token)?
                } else {
                    self.anonymous_blank()?
                };
                let link_reifier = self.share(&reifier);
                let item = self.annotation_link(&base, link_reifier)?;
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
                    let reifier = self.anonymous_blank()?;
                    let link_reifier = self.share(&reifier);
                    let link = self.annotation_link(&base, link_reifier)?;
                    (reifier, Some(link))
                };
                self.frames.push(Frame::Annotation(base));
                self.next = Some(Continuation::Predicate(reifier));
                Ok(link)
            }
            separator => {
                if let Some(previous) = previous {
                    self.release(previous);
                }
                let [subject, predicate, object] = base;
                let finished = self.finish_statement(&subject, &predicate, separator);
                self.release(subject);
                self.release(predicate);
                self.release(object);
                finished.map(|()| None)
            }
        }
    }

    /// The statement `reifier rdf:reifies <<( base )>>`, holding `reifier`.
    pub(super) fn annotation_link(
        &mut self,
        base: &[TermId; 3],
        reifier: TermId,
    ) -> Result<Emitted, ReadError> {
        let mut depth = self.frames.len();
        let mut object = &base[2];
        loop {
            if depth == Self::MAX_NESTING_DEPTH {
                return Err(ReadError::NestingLimit {
                    limit: Self::MAX_NESTING_DEPTH,
                });
            }
            depth += 1;
            match self.store.triple_parts(object) {
                Some(inner) => object = &inner[2],
                None => break,
            }
        }
        let triple = [
            self.share(&base[0]),
            self.share(&base[1]),
            self.share(&base[2]),
        ];
        let reifies = self.builtin(BuiltinIri::Reifies)?;
        let term = self.store.hold(Held::Triple(triple));
        Ok(self.list_item(reifier, reifies, term))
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
            self.next = Some(Continuation::Predicate(self.share(&blank)));
            self.frames.push(Frame::PropertyList { blank, parent });
        } else if peek_token!(self, true) == &Token::Symbol(b')') {
            take_token!(self, false);
            let nil = self.builtin(BuiltinIri::Nil)?;
            self.next = Some(Continuation::ReturnValue(parent, nil));
        } else {
            let cell = self.anonymous_blank()?;
            let head = self.share(&cell);
            self.next = Some(Continuation::CollectionMember);
            self.frames.push(Frame::Collection { head, cell, parent });
        }
        Ok(())
    }

    pub(super) fn close_property_list(&mut self) -> Result<(), ReadError> {
        let Some(Frame::PropertyList { blank, parent }) = self.frames.pop() else {
            return Err(ReadError::Syntax("property list before closing bracket"));
        };
        self.next = Some(Continuation::ReturnValue(parent, blank));
        Ok(())
    }

    pub(super) async fn end_standalone_property_list(&mut self) -> Result<bool, ReadError> {
        let in_graph = self.graph.is_some();
        match peek_token!(self, false) {
            Token::Symbol(b'.') => {}
            Token::Symbol(b'}') if in_graph => self.close_graph(),
            _ => return Ok(false),
        }
        take_token!(self, false);
        Ok(true)
    }

    pub(super) fn collection_first(&mut self, value: TermId) -> Result<Emitted, ReadError> {
        let Some(Frame::Collection { cell, .. }) = self.frames.last() else {
            return Err(ReadError::Syntax("collection member context"));
        };
        let subject = self.store.share(cell);
        let predicate = self.builtin(BuiltinIri::First)?;
        self.next = Some(Continuation::CollectionRest);
        Ok(self.list_item(subject, predicate, value))
    }

    pub(super) async fn collection_rest(&mut self) -> Result<Emitted, ReadError> {
        let predicate = self.builtin(BuiltinIri::Rest)?;
        let (cell, rest) = match peek_token!(self, true) {
            Token::Symbol(b')') => {
                take_token!(self, false);
                let Some(Frame::Collection { head, cell, parent }) = self.frames.pop() else {
                    return Err(ReadError::Syntax("collection before closing parenthesis"));
                };
                let nil = self.builtin(BuiltinIri::Nil)?;
                self.next = Some(Continuation::ReturnValue(parent, head));
                (cell, nil)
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
                let shared = self.share(&next);
                let Some(Frame::Collection { cell, .. }) = self.frames.last_mut() else {
                    return Err(ReadError::Syntax("collection continuation"));
                };
                self.next = Some(Continuation::CollectionMember);
                (std::mem::replace(cell, shared), next)
            }
            _ => {
                return Err(ReadError::Syntax(
                    "collection member or closing parenthesis",
                ));
            }
        };
        Ok(self.list_item(cell, predicate, rest))
    }

    /// A statement of the open graph block, holding its three terms.
    pub(super) fn list_item(
        &mut self,
        subject: TermId,
        predicate: TermId,
        object: TermId,
    ) -> Emitted {
        let graph = self.current_graph();
        Emitted::Quad([subject, predicate, object], graph)
    }
}
