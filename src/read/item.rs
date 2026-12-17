//! The pull loop: resume the continuation or start a statement.

use tokio::io::AsyncRead;

use super::{Continuation, Emitted, NestedParent, ReadError, TurtleReader, names::directive};
use crate::read_lexer::Token;

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    /// Parse until the next item; `None` at a successful end.
    pub(super) async fn parse_item(&mut self) -> Result<Option<Emitted>, ReadError> {
        loop {
            if let Some(next) = self.next.take() {
                let (subject, predicate) = match next {
                    Continuation::Annotation(base, reifier) => {
                        if let Some(item) = self.annotation(base, reifier).await? {
                            return Ok(Some(item));
                        }
                        continue;
                    }
                    Continuation::Predicate(subject) => {
                        let predicate = self.predicate().await?;
                        (subject, predicate)
                    }
                    Continuation::PredicateList(subject) => match self.predicate_list().await? {
                        Some(predicate) => (subject, predicate),
                        None => {
                            self.release(subject);
                            continue;
                        }
                    },
                    Continuation::Object(subject, predicate) => (subject, predicate),
                    Continuation::ReturnValue(NestedParent::Object(subject, predicate), value) => {
                        let separator = take_token!(self, false);
                        return self.quad(subject, predicate, value, separator).map(Some);
                    }
                    Continuation::ReturnValue(
                        NestedParent::Subject {
                            optional_predicates,
                        },
                        value,
                    ) => {
                        if optional_predicates && self.end_standalone_property_list().await? {
                            self.release(value);
                            continue;
                        }
                        let predicate = self.predicate().await?;
                        (value, predicate)
                    }
                    Continuation::ReturnValue(NestedParent::CollectionMember, value) => {
                        return self.collection_first(value).map(Some);
                    }
                    Continuation::ReifiedSubject => {
                        let token = take_token!(self, false);
                        if token == Token::ReifiedOpen {
                            self.start_reified(NestedParent::ReifiedSubject)?;
                            continue;
                        }
                        let subject = self.subject(token)?;
                        if let Some(item) = self.reified_object(subject).await? {
                            return Ok(Some(item));
                        }
                        continue;
                    }
                    Continuation::ReturnValue(NestedParent::ReifiedSubject, subject) => {
                        if let Some(item) = self.reified_object(subject).await? {
                            return Ok(Some(item));
                        }
                        continue;
                    }
                    Continuation::ReturnValue(
                        NestedParent::ReifiedObject(subject, predicate),
                        value,
                    ) => {
                        return self
                            .finish_reified(subject, predicate, value)
                            .await
                            .map(Some);
                    }
                    Continuation::CollectionMember => {
                        let member = take_token!(self, true);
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
                        return self.collection_first(member).map(Some);
                    }
                    Continuation::CollectionRest => {
                        return self.collection_rest().await.map(Some);
                    }
                };
                let object = take_token!(self, true);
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
                let separator = take_token!(self, false);
                return self.quad(subject, predicate, object, separator).map(Some);
            }

            let token = take_token!(self, false);
            match token {
                Token::End if self.graph.is_none() => return Ok(None),
                Token::End => return Err(ReadError::Syntax("closing graph brace")),
                Token::Symbol(b'}') if self.graph.is_some() => self.close_graph(),
                Token::Symbol(b'{') => return self.open_graph(None).map(Some),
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
                    self.lexer.recycle(keyword);
                    let label = take_token!(self, false);
                    let graph = self.subject(label)?;
                    self.expect_symbol(b'{').await?;
                    return self.open_graph(Some(graph)).map(Some);
                }
                Token::Word(keyword) if directive(&keyword).is_some() => {
                    if self.graph.is_some() {
                        return Err(ReadError::Syntax("directive outside graph block"));
                    }
                    self.directive(&keyword).await?;
                    self.lexer.recycle(keyword);
                }
                token => {
                    let subject = self.subject(token)?;
                    if peek_token!(self, false) == &Token::Symbol(b'{') {
                        take_token!(self, false);
                        return self.open_graph(Some(subject)).map(Some);
                    }
                    self.next = Some(Continuation::Predicate(subject));
                }
            }
        }
    }
}
