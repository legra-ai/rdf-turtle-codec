//! Directives, IRIs, blank nodes and token lookahead.

use std::fmt::Write;

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_winnow::is_blank_node_label;
use tokio::io::AsyncRead;

use super::{ReadError, TurtleReader};
use crate::{RdfVersion, read_lexer::Token, read_store::TermId};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub(super) async fn directive(&mut self, keyword: &str) -> Result<(), ReadError> {
        let Some((name, dot)) = directive(keyword) else {
            unreachable!()
        };
        match name {
            Directive::Base => {
                let Token::Iri(base) = take_token!(self, false) else {
                    return Err(ReadError::Syntax("base IRI"));
                };
                let base = self.reference(base)?;
                self.prefixes.set_base(Some(base));
                self.iris.forget();
            }
            Directive::Prefix => {
                let Token::Word(prefix) = take_token!(self, false) else {
                    return Err(ReadError::Syntax("prefix declaration"));
                };
                let label = prefix
                    .strip_suffix(':')
                    .ok_or(ReadError::Syntax("prefix colon"))
                    .map(str::to_owned)
                    .and_then(|label| {
                        PrefixLabel::try_new(label).map_err(|_| ReadError::Syntax("prefix label"))
                    });
                self.lexer.recycle(prefix);
                let label = label?;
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
                let Token::Iri(namespace) = take_token!(self, false) else {
                    return Err(ReadError::Syntax("namespace IRI"));
                };
                let namespace = self.reference(namespace)?;
                // Replace policy: redeclaration never fails.
                self.prefixes
                    .declare(label, namespace)
                    .map_err(|_| ReadError::Syntax("prefix declaration"))?;
                self.iris.forget();
            }
            Directive::Version => {
                let Token::String(version) = take_token!(self, false) else {
                    return Err(ReadError::Syntax("quoted version"));
                };
                // Version announcements are hints. The caller selects the
                // parser mode for the entire input.
                let known = matches!(version.as_str(), "1.1" | "1.2-basic" | "1.2");
                self.lexer.recycle(version);
                if self.version != RdfVersion::V12 || !known {
                    return Err(ReadError::Unsupported("version directive or value"));
                }
            }
        }
        if dot {
            self.expect_symbol(b'.').await?;
        }
        Ok(())
    }

    pub(super) fn anonymous_blank(&mut self) -> Result<TermId, ReadError> {
        let index = self.anonymous_count;
        self.anonymous_count = index.checked_add(1).ok_or(ReadError::BlankNodeExhausted)?;
        // "[" cannot appear in BLANK_NODE_LABEL. Keep generated identities
        // in the caller's document scope without colliding with source labels.
        let mut label = self.lexer.pool.take();
        write!(label, "[]{index}").expect("writing to a String succeeds");
        Ok(self.store.blank(label))
    }

    /// A `_:label` word as a blank node, its buffer reused for the label.
    pub(super) fn blank(&mut self, mut word: String) -> Result<TermId, ReadError> {
        word.drain(..2);
        if !is_blank_node_label(&word) {
            let reason = if word.is_empty() {
                "nonempty name"
            } else {
                "RDF name"
            };
            self.lexer.recycle(word);
            return Err(ReadError::Syntax(reason));
        }
        Ok(self.store.blank(word))
    }

    pub(super) fn iri(&mut self, token: Token) -> Result<TermId, ReadError> {
        let iri = match token {
            Token::Iri(reference) => self.reference(reference)?,
            Token::Word(word) => {
                let expanded = self.iris.expand(
                    &self.prefixes,
                    &word,
                    self.syntax.name_syntax(),
                    &mut self.lexer.pool,
                );
                self.lexer.recycle(word);
                let expanded = expanded.map_err(ReadError::Name)?;
                self.check_iri_size(expanded.as_str())?;
                expanded
            }
            _ => return Err(ReadError::Syntax("IRI")),
        };
        Ok(self.store.iri(iri))
    }

    pub(super) fn reference(&mut self, reference: String) -> Result<Iri<String>, ReadError> {
        // Absolute references skip resolution: the common case stays one parse.
        let resolved = match self.iris.parse(reference) {
            Ok(iri) => iri,
            Err(reference) => {
                let resolved =
                    self.prefixes
                        .resolve(&reference)
                        .map_err(|error| match self.prefixes.base() {
                            Some(_) => ReadError::Name(error),
                            None => ReadError::Syntax("absolute IRI or defined base"),
                        });
                self.lexer.recycle(reference);
                resolved?
            }
        };
        self.check_iri_size(resolved.as_str())?;
        Ok(resolved)
    }

    pub(super) fn check_iri_size(&self, iri: &str) -> Result<(), ReadError> {
        if iri.len() > self.limits.token_bytes.get() {
            return Err(ReadError::TokenLimit {
                limit: self.limits.token_bytes.get(),
            });
        }
        Ok(())
    }

    /// The next token if it is buffered, without awaiting.
    pub(super) fn take_ready(&mut self, numeric_position: bool) -> Option<Token> {
        self.lookahead
            .take()
            .or_else(|| self.lexer.next_buffered(numeric_position))
    }

    /// Peek the next token if it is buffered, without awaiting.
    pub(super) fn peek_ready(&mut self, numeric_position: bool) -> Option<&Token> {
        if self.lookahead.is_none() {
            self.lookahead = self.lexer.next_buffered(numeric_position);
        }
        self.lookahead.as_ref()
    }

    pub(super) async fn peek_token(&mut self, numeric_position: bool) -> Result<&Token, ReadError> {
        if self.lookahead.is_none() {
            let token = match self.lexer.next_buffered(numeric_position) {
                Some(token) => token,
                None => self.lexer.next(numeric_position).await?,
            };
            self.lookahead = Some(token);
        }
        Ok(self.lookahead.as_ref().expect("lookahead was populated"))
    }

    pub(super) async fn take(&mut self) -> Result<Token, ReadError> {
        self.take_token(false).await
    }

    pub(super) async fn take_token(&mut self, numeric_position: bool) -> Result<Token, ReadError> {
        if let Some(token) = self.lookahead.take() {
            return Ok(token);
        }
        match self.lexer.next_buffered(numeric_position) {
            Some(token) => Ok(token),
            None => self.lexer.next(numeric_position).await,
        }
    }

    pub(super) async fn expect_symbol(&mut self, symbol: u8) -> Result<(), ReadError> {
        if self.take().await? != Token::Symbol(symbol) {
            return Err(ReadError::Syntax("required punctuation"));
        }
        Ok(())
    }
}

pub(super) enum Directive {
    Prefix,
    Base,
    Version,
}

pub(super) fn directive(word: &str) -> Option<(Directive, bool)> {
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
