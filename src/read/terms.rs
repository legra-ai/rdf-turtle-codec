//! Subjects, predicates, objects, literals and RDF 1.2 triple terms.

use rdf_structural_model::{BaseDirection, Literal};
use rdf_winnow::{Input, LangDirection, NumericKind, boolean_literal, lang_tag, numeric_literal};
use tokio::io::AsyncRead;

use super::{Continuation, Emitted, Frame, NestedParent, ReadError, TurtleReader};
use crate::{
    RdfVersion,
    read_lexer::Token,
    read_store::{Datatype, Held, HeldLiteral, Language, TermId, TermStore, ViewContext},
    read_vocabulary::BuiltinIri,
};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub(super) fn builtin(&mut self, builtin: BuiltinIri) -> Result<TermId, ReadError> {
        self.check_iri_size(self.vocabulary.get(builtin).as_str())?;
        Ok(self.store.builtin(builtin))
    }

    pub(super) async fn predicate(&mut self) -> Result<TermId, ReadError> {
        let token = take_token!(self, false);
        match token {
            Token::Word(word) if word == "a" => {
                self.lexer.recycle(word);
                self.builtin(BuiltinIri::Type)
            }
            token => self.iri(token),
        }
    }

    pub(super) fn subject(&mut self, token: Token) -> Result<TermId, ReadError> {
        match token {
            Token::AnonymousBlank => self.anonymous_blank(),
            Token::Word(word) if word.starts_with("_:") => self.blank(word),
            token => self.iri(token),
        }
    }

    pub(super) async fn object(&mut self, token: Token) -> Result<TermId, ReadError> {
        match token {
            Token::TripleOpen => self.triple_term().await,
            Token::String(value) | Token::LongString(value) => self.literal(value).await,
            token => self.resource_object(token),
        }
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
        subject: TermId,
    ) -> Result<Option<Emitted>, ReadError> {
        let predicate = self.predicate().await?;
        let token = take_token!(self, true);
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
        subject: TermId,
        predicate: TermId,
        object: TermId,
    ) -> Result<Emitted, ReadError> {
        let token = take_token!(self, false);
        let reifier = if token == Token::Symbol(b'~') {
            let token = take_token!(self, false);
            if token == Token::ReifiedClose {
                self.anonymous_blank()?
            } else {
                let reifier = self.subject(token)?;
                if take_token!(self, false) != Token::ReifiedClose {
                    return Err(ReadError::Syntax("reified triple closing delimiter"));
                }
                reifier
            }
        } else if token == Token::ReifiedClose {
            self.anonymous_blank()?
        } else {
            return Err(ReadError::Syntax(
                "reifier or reified triple closing delimiter",
            ));
        };
        let reifies = self.builtin(BuiltinIri::Reifies)?;
        let Some(Frame::Reified(parent)) = self.frames.pop() else {
            return Err(ReadError::Syntax("reified triple context"));
        };
        self.next = Some(Continuation::ReturnValue(parent, self.share(&reifier)));
        let triple = self.store.hold(Held::Triple([subject, predicate, object]));
        Ok(self.list_item(reifier, reifies, triple))
    }

    pub(super) async fn triple_term(&mut self) -> Result<TermId, ReadError> {
        if self.version != RdfVersion::V12 {
            return Err(ReadError::Unsupported("triple term in RDF 1.1"));
        }
        // bounded: at most `MAX_NESTING_DEPTH` frames.
        let mut frames = Vec::new();
        let mut object = loop {
            if self.frames.len() + frames.len() == Self::MAX_NESTING_DEPTH {
                return Err(ReadError::NestingLimit {
                    limit: Self::MAX_NESTING_DEPTH,
                });
            }
            let token = take_token!(self, false);
            let subject = self.subject(token)?;
            let predicate = self.predicate().await?;
            frames.push((subject, predicate));
            let token = take_token!(self, true);
            if token != Token::TripleOpen {
                break self.atomic_object(token).await?;
            }
        };

        while let Some((subject, predicate)) = frames.pop() {
            self.expect_symbol(b')').await?;
            self.lexer.triple_close_suffix().await?;
            object = self.store.hold(Held::Triple([subject, predicate, object]));
        }
        Ok(object)
    }

    pub(super) async fn atomic_object(&mut self, token: Token) -> Result<TermId, ReadError> {
        match token {
            Token::String(value) | Token::LongString(value) => self.literal(value).await,
            token => self.resource_object(token),
        }
    }

    /// An object that is not a quoted literal or triple term, read without
    /// awaiting.
    fn resource_object(&mut self, token: Token) -> Result<TermId, ReadError> {
        match token {
            Token::AnonymousBlank => self.anonymous_blank(),
            Token::Word(word) if word.starts_with("_:") => self.blank(word),
            Token::Word(word) if !word.contains(':') => self.shorthand_literal(word),
            token => self.iri(token),
        }
    }

    pub(super) fn shorthand_literal(&mut self, mut lexical: String) -> Result<TermId, ReadError> {
        // The shared parsers accept partial byte streams. Supply a delimiter
        // and require that the production consume the complete lexer token.
        lexical.push(' ');
        let datatype = {
            let mut input = Input::new(lexical.as_bytes());
            // Only `true` and `false` start with a letter; skipping the
            // Boolean parser otherwise avoids building its error.
            if lexical.starts_with(['t', 'f'])
                && boolean_literal(&mut input).is_ok()
                && &**input == b" "
            {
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
        self.check_iri_size(self.vocabulary.get(datatype).as_str())?;
        Ok(self.store.hold(Held::Literal(HeldLiteral {
            lexical,
            datatype: Datatype::Builtin(datatype),
            language: None,
        })))
    }

    pub(super) async fn literal(&mut self, lexical: String) -> Result<TermId, ReadError> {
        let literal = match peek_token!(self, false) {
            Token::Datatype => {
                take_token!(self, false);
                let token = take_token!(self, false);
                let datatype = self.datatype(token)?;
                HeldLiteral {
                    lexical,
                    datatype,
                    language: None,
                }
            }
            Token::Word(word) if word.starts_with('@') => {
                let Token::Word(word) = take_token!(self, false) else {
                    unreachable!()
                };
                let language = self.language(word)?;
                HeldLiteral {
                    lexical,
                    datatype: Datatype::Builtin(BuiltinIri::implied_datatype(
                        true,
                        language.direction.is_some(),
                    )),
                    language: Some(language),
                }
            }
            _ => HeldLiteral {
                lexical,
                datatype: Datatype::Builtin(BuiltinIri::XsdString),
                language: None,
            },
        };
        Ok(self.store.hold(Held::Literal(literal)))
    }

    /// The datatype after `^^`, which must not be a language datatype.
    fn datatype(&mut self, token: Token) -> Result<Datatype, ReadError> {
        let id = self.iri(token)?;
        let datatype = match self.store.get(&id) {
            Held::Builtin(builtin) => Datatype::Builtin(*builtin),
            Held::Iri(_) => {
                let Held::Iri(iri) = self.store.take_held(id) else {
                    unreachable!()
                };
                Datatype::Iri(iri)
            }
            _ => unreachable!("an IRI was read"),
        };
        let probe = HeldLiteral {
            lexical: String::new(),
            datatype,
            language: None,
        };
        let cx = ViewContext {
            scope: &self.scope,
            vocabulary: &self.vocabulary,
            tags: &self.tags,
        };
        Literal::try_new("", TermStore::metadata(&probe, &cx))
            .map_err(|_| ReadError::Syntax("literal datatype"))?;
        Ok(probe.datatype)
    }

    /// A language tag token, `@` included, checked once here.
    fn language(&mut self, mut word: String) -> Result<Language, ReadError> {
        word.push(' ');
        let (range, direction) = {
            let mut input = Input::new(word.as_bytes());
            let tag = lang_tag(&mut input).map_err(|_| ReadError::Syntax("language tag"))?;
            if &**input != b" " {
                return Err(ReadError::Syntax("complete language tag"));
            }
            let start = tag.tag.as_ptr() as usize - word.as_ptr() as usize;
            (start..start + tag.tag.len(), tag.direction)
        };
        let direction = match direction {
            None => None,
            Some(_) if self.version != RdfVersion::V12 => {
                return Err(ReadError::Unsupported("directional literal in RDF 1.1"));
            }
            Some(LangDirection::Ltr) => Some(BaseDirection::Ltr),
            Some(LangDirection::Rtl) => Some(BaseDirection::Rtl),
        };
        self.tags
            .check(&word[range.clone()])
            .map_err(|_| ReadError::Syntax("language tag"))?;
        word.truncate(range.end);
        word.drain(..range.start);
        Ok(Language {
            tag: word,
            direction,
        })
    }
}
