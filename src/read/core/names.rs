//! Directives, IRIs and blank nodes.

use iri_namespace::PrefixLabel;
use iri_rfc3987::{Iri, IriRef};

use super::{Core, Halt};
use crate::{
    RdfVersion, ReadError,
    read::{
        escapes::Escapes,
        lexeme::{Kind, Lexeme},
        window::Window,
    },
    read_iris::PrefixedName,
    read_store::{Shape, TermId},
};

/// A directive keyword, and whether a `.` ends it (the `@` forms).
#[derive(Clone, Copy)]
pub(super) enum Directive {
    Prefix { dot: bool },
    Base { dot: bool },
    Version { dot: bool },
}

impl Directive {
    pub(super) fn of(word: &str) -> Option<Self> {
        match word {
            "@prefix" => Some(Self::Prefix { dot: true }),
            "@base" => Some(Self::Base { dot: true }),
            "@version" => Some(Self::Version { dot: true }),
            word if word.eq_ignore_ascii_case("PREFIX") => Some(Self::Prefix { dot: false }),
            word if word.eq_ignore_ascii_case("BASE") => Some(Self::Base { dot: false }),
            word if word.eq_ignore_ascii_case("VERSION") => Some(Self::Version { dot: false }),
            _ => None,
        }
    }
}

impl Core {
    pub(super) fn directive(&mut self, w: &mut Window, directive: Directive) -> Result<(), Halt> {
        let dot = match directive {
            Directive::Base { dot } => {
                let token = w.take()?;
                if token.kind != Kind::Iri {
                    return Err(ReadError::Syntax("base IRI").into());
                }
                let base = self.reference(w, token)?;
                self.prefixes.set_base(Some(base));
                self.iris.forget();
                self.store.table.invalidate();
                dot
            }
            Directive::Prefix { dot } => {
                self.prefix(w)?;
                dot
            }
            Directive::Version { dot } => {
                let token = w.take()?;
                if token.kind != Kind::String || token.mark() != 0 {
                    return Err(ReadError::Syntax("quoted version").into());
                }
                self.scratch.clear();
                Escapes::String.decode_into(w.text(&token), &mut self.scratch)?;
                // Version announcements are hints. The caller selects the
                // parser mode for the entire input.
                let known = matches!(self.scratch.as_str(), "1.1" | "1.2-basic" | "1.2");
                if self.version != RdfVersion::V12 || !known {
                    return Err(ReadError::Unsupported("version directive or value").into());
                }
                dot
            }
        };
        if dot {
            self.expect_symbol(w, b'.')?;
        }
        Ok(())
    }

    /// `prefix: <namespace>`, after the keyword.
    fn prefix(&mut self, w: &mut Window) -> Result<(), Halt> {
        let token = w.take()?;
        if token.kind != Kind::Name {
            return Err(ReadError::Syntax("prefix declaration").into());
        }
        let text = w.text(&token);
        if token.mark() + 1 != text.len() {
            return Err(ReadError::Syntax("prefix colon").into());
        }
        let label = PrefixLabel::try_new(text[..token.mark()].to_owned())
            .map_err(|_| ReadError::Syntax("prefix label"))?;
        if !self.syntax.name_syntax().accepts_prefix(&label) {
            return Err(ReadError::Syntax("prefix label").into());
        }
        if self.prefixes.len() == self.limits.prefixes
            && self.prefixes.get(label.as_str()).is_none()
        {
            return Err(ReadError::PrefixLimit {
                limit: self.limits.prefixes,
            }
            .into());
        }
        let token = w.take()?;
        if token.kind != Kind::Iri {
            return Err(ReadError::Syntax("namespace IRI").into());
        }
        let namespace = self.reference(w, token)?;
        // Replace policy: redeclaration never fails.
        self.prefixes
            .declare(label, namespace)
            .map_err(|_| ReadError::Syntax("prefix declaration"))?;
        self.iris.forget();
        self.store.table.invalidate();
        Ok(())
    }

    /// An IRI reference token as an owned, resolved IRI.
    fn reference(&mut self, w: &Window, token: Lexeme) -> Result<Iri<String>, Halt> {
        self.resolve_into(w, token, String::new())
            .map_err(|(error, _)| error)
    }

    pub(super) fn anonymous_blank(&mut self) -> Result<TermId, Halt> {
        let index = self.anonymous_count;
        self.anonymous_count = index.checked_add(1).ok_or(ReadError::BlankNodeExhausted)?;
        let id = self.store.vacant();
        self.store.slot_mut(&id).set_anonymous(index);
        Ok(id)
    }

    /// A `_:label` token as a blank node.
    pub(super) fn blank(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
        let id = self.store.vacant();
        let slot = self.store.slot_mut(&id);
        slot.text_mut().push_str(w.text(&token));
        slot.shape = Shape::Blank;
        Ok(id)
    }

    /// An IRI reference or prefixed name as a held IRI. `expected` names what
    /// may stand here, for any other token.
    #[inline]
    pub(super) fn iri(
        &mut self,
        w: &Window,
        token: Lexeme,
        expected: &'static str,
    ) -> Result<TermId, Halt> {
        if !matches!(token.kind, Kind::Iri | Kind::Name) {
            return Err(ReadError::Syntax(expected).into());
        }
        let id = self.store.vacant();
        self.write_iri(w, token, &id)?;
        self.store.slot_mut(&id).shape = Shape::Iri;
        Ok(id)
    }

    /// Resolve an IRI reference or expand a prefixed name, which the caller
    /// checked `token` to be, for `id`'s slot:
    /// from the interned table when the token was read recently, else
    /// into a free table entry, else into the slot itself.
    pub(super) fn write_iri(&mut self, w: &Window, token: Lexeme, id: &TermId) -> Result<(), Halt> {
        let text = w.text(&token);
        let bucket = match self.store.table.lookup(token.kind, text) {
            Ok(interned) => {
                self.store.slot_mut(id).set_interned(interned);
                return Ok(());
            }
            Err(bucket) => bucket,
        };
        if let Some((entry, buffer)) = self.store.table.claim(bucket) {
            return match self.resolve_into(w, token, buffer) {
                Ok(iri) => {
                    let interned = self.store.table.fill(entry, token.kind, text, iri);
                    self.store.slot_mut(id).set_interned(interned);
                    Ok(())
                }
                Err((error, buffer)) => {
                    self.store.table.unclaim(entry, buffer);
                    Err(error)
                }
            };
        }
        let buffer = self.store.slot_mut(id).iri_buffer();
        match self.resolve_into(w, token, buffer) {
            Ok(iri) => {
                self.store.slot_mut(id).set_iri(iri);
                Ok(())
            }
            Err((error, buffer)) => {
                self.store.slot_mut(id).restore_buffer(buffer);
                Err(error)
            }
        }
    }

    /// Resolve an IRI reference or expand a prefixed name into `buffer`,
    /// within the token limit. A failure gives the buffer back.
    fn resolve_into(
        &mut self,
        w: &Window,
        token: Lexeme,
        mut buffer: String,
    ) -> Result<Iri<String>, (Halt, String)> {
        let text = w.text(&token);
        let iri = match token.kind {
            Kind::Iri => {
                if token.escaped {
                    if let Err(error) = Escapes::Iri.decode_into(text, &mut buffer) {
                        return Err((error.into(), buffer));
                    }
                } else {
                    buffer.push_str(text);
                }
                // Absolute references skip resolution: the common case
                // stays one parse.
                match self.iris.parse(buffer) {
                    Ok(iri) => iri,
                    Err(reference) => match self.prefixes.resolve(&reference) {
                        Ok(resolved) => resolved,
                        Err(error) => {
                            let error = if self.prefixes.base().is_none()
                                && IriRef::parse(reference.as_str()).is_ok()
                            {
                                ReadError::RelativeIri {
                                    reference: text.into(),
                                }
                            } else {
                                ReadError::Name(error)
                            };
                            return Err((error.into(), reference));
                        }
                    },
                }
            }
            Kind::Name => {
                let colon = token.mark();
                let name = PrefixedName {
                    prefix: &text[..colon],
                    local: &text[colon + 1..],
                    escaped: token.escaped,
                };
                let syntax = self.syntax.name_syntax();
                match self.iris.expand(&self.prefixes, name, syntax, buffer) {
                    Ok(iri) => iri,
                    Err((error, buffer)) => return Err((ReadError::Name(error).into(), buffer)),
                }
            }
            _ => return Err((ReadError::Syntax("IRI").into(), buffer)),
        };
        if let Err(error) = self.check_iri_size(iri.as_str()) {
            return Err((error.into(), iri.into_string()));
        }
        Ok(iri)
    }

    pub(super) fn check_iri_size(&self, iri: &str) -> Result<(), ReadError> {
        if iri.len() > self.limits.token_bytes.get() {
            return Err(ReadError::TokenLimit {
                limit: self.limits.token_bytes.get(),
            });
        }
        Ok(())
    }
}
