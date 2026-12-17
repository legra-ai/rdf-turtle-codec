//! Subjects, predicates, objects, literals and RDF 1.2 triple terms.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, DatasetItem, LanguageTag, Literal, Subject, Term, Triple,
};
use rdf_winnow::{Input, LangDirection, NumericKind, boolean_literal, lang_tag, numeric_literal};
use tokio::io::AsyncRead;

use super::{Continuation, Frame, NestedParent, ReadError, TurtleReader};
use crate::{RdfVersion, read_lexer::Token, read_vocabulary::BuiltinIri};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub(super) fn builtin_iri(&self, builtin: BuiltinIri) -> Result<Iri<String>, ReadError> {
        let iri = self.vocabulary.get(builtin);
        self.check_iri_size(iri.as_str())?;
        Ok(iri.clone())
    }

    pub(super) async fn predicate(&mut self) -> Result<Iri<String>, ReadError> {
        let token = self.take().await?;
        match token {
            Token::Word(word) if word == "a" => {
                self.lexer.recycle_word(word);
                self.builtin_iri(BuiltinIri::Type)
            }
            token => self.iri(token),
        }
    }

    pub(super) fn subject(&mut self, token: Token) -> Result<Subject, ReadError> {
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

    pub(super) async fn object(&mut self, token: Token) -> Result<Term, ReadError> {
        if token == Token::TripleOpen {
            return self.triple_term().await;
        }
        self.atomic_object(token).await
    }

    pub(super) fn start_reified(&mut self, parent: NestedParent) -> Result<(), ReadError> {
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

    pub(super) async fn reified_object(
        &mut self,
        subject: Subject,
    ) -> Result<Option<DatasetItem>, ReadError> {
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

    pub(super) async fn finish_reified(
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

    pub(super) async fn triple_term(&mut self) -> Result<Term, ReadError> {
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

    pub(super) async fn atomic_object(&mut self, token: Token) -> Result<Term, ReadError> {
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

    pub(super) fn shorthand_literal(&self, mut lexical: String) -> Result<Literal, ReadError> {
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

    pub(super) async fn literal(&mut self, value: String) -> Result<Literal, ReadError> {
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
}
