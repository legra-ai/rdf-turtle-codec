//! Directives, IRIs and blank nodes.

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;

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
        Ok(())
    }

    /// An IRI reference token as an owned, resolved IRI.
    fn reference(&mut self, w: &Window, token: Lexeme) -> Result<Iri<String>, Halt> {
        let id = self.store.vacant();
        let written = self.write_iri(w, token, &id);
        let iri = written.map(|()| {
            self.store
                .slot_mut(&id)
                .take_iri()
                .expect("an IRI was written")
        });
        self.store.release(id);
        iri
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

    /// An IRI reference or prefixed name as a held IRI.
    pub(super) fn iri(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
        let id = self.store.vacant();
        self.write_iri(w, token, &id)?;
        self.store.slot_mut(&id).shape = Shape::Iri;
        Ok(id)
    }

    /// Resolve an IRI reference or expand a prefixed name into `id`'s slot.
    pub(super) fn write_iri(&mut self, w: &Window, token: Lexeme, id: &TermId) -> Result<(), Halt> {
        let text = w.text(&token);
        let limit = self.limits.token_bytes.get();
        let slot = self.store.slot_mut(id);
        let mut buffer = slot.iri_buffer();
        let iri = match token.kind {
            Kind::Iri => {
                if token.escaped {
                    if let Err(error) = Escapes::Iri.decode_into(text, &mut buffer) {
                        slot.restore_buffer(buffer);
                        return Err(error.into());
                    }
                } else {
                    buffer.push_str(text);
                }
                // Absolute references skip resolution: the common case
                // stays one parse.
                match self.iris.parse(buffer) {
                    Ok(iri) => iri,
                    Err(reference) => {
                        let resolved =
                            self.prefixes.resolve(&reference).map_err(|error| {
                                match self.prefixes.base() {
                                    Some(_) => ReadError::Name(error),
                                    None => ReadError::Syntax("absolute IRI or defined base"),
                                }
                            });
                        slot.restore_buffer(reference);
                        resolved?
                    }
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
                    Err((error, buffer)) => {
                        slot.restore_buffer(buffer);
                        return Err(ReadError::Name(error).into());
                    }
                }
            }
            _ => {
                slot.restore_buffer(buffer);
                return Err(ReadError::Syntax("IRI").into());
            }
        };
        let too_long = iri.as_str().len() > limit;
        slot.set_iri(iri);
        if too_long {
            return Err(ReadError::TokenLimit { limit }.into());
        }
        Ok(())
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
