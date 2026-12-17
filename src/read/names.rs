//! Directives, IRIs, blank nodes and token lookahead.

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, GraphName, Subject, Term};
use rdf_winnow::pn::{is_pn_chars, is_pn_chars_u};
use tokio::io::AsyncRead;

use super::{ReadError, TurtleReader};
use crate::{RdfVersion, read_lexer::Token};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub(super) async fn directive(&mut self, keyword: &str) -> Result<(), ReadError> {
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

    pub(super) fn anonymous_blank(&mut self) -> Result<BlankNodeId, ReadError> {
        let index = self.anonymous_count;
        self.anonymous_count = index.checked_add(1).ok_or(ReadError::BlankNodeExhausted)?;
        // "[" cannot appear in BLANK_NODE_LABEL. Keep generated identities
        // in the caller's document scope without colliding with source labels.
        Ok(
            BlankNodeId::try_new(self.scope.clone(), format!("[]{index}"))
                .expect("generated label is nonempty"),
        )
    }

    pub(super) fn blank(&self, label: &str) -> Result<BlankNodeId, ReadError> {
        check_name(label, |ch| is_pn_chars_u(ch) || ch.is_ascii_digit(), false)?;
        BlankNodeId::try_new(self.scope.clone(), label.into())
            .map_err(|_| ReadError::Syntax("blank node label"))
    }

    pub(super) fn iri(&mut self, token: Token) -> Result<Iri<String>, ReadError> {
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

    pub(super) fn reference(&self, reference: String) -> Result<Iri<String>, ReadError> {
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

    pub(super) fn check_iri_size(&self, iri: &str) -> Result<(), ReadError> {
        if iri.len() > self.limits.token_bytes.get() {
            return Err(ReadError::TokenLimit {
                limit: self.limits.token_bytes.get(),
            });
        }
        Ok(())
    }

    pub(super) async fn peek(&mut self) -> Result<&Token, ReadError> {
        self.peek_token(false).await
    }

    pub(super) async fn peek_token(&mut self, numeric_position: bool) -> Result<&Token, ReadError> {
        if self.lookahead.is_none() {
            self.lookahead = Some(self.lexer.next(numeric_position).await?);
        }
        Ok(self.lookahead.as_ref().expect("lookahead was populated"))
    }

    pub(super) async fn take(&mut self) -> Result<Token, ReadError> {
        self.take_token(false).await
    }

    pub(super) async fn take_token(&mut self, numeric_position: bool) -> Result<Token, ReadError> {
        match self.lookahead.take() {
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

pub(super) fn as_object(subject: Subject) -> Term {
    match subject {
        Subject::Iri(iri) => Term::Iri(iri),
        Subject::BlankNode(blank) => Term::BlankNode(blank),
        Subject::Extension(never) => match never {},
    }
}

pub(super) fn graph_name(subject: Subject) -> GraphName {
    match subject {
        Subject::Iri(iri) => GraphName::Iri(iri),
        Subject::BlankNode(blank) => GraphName::BlankNode(blank),
        Subject::Extension(never) => match never {},
    }
}

pub(super) fn check_name(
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
