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
    read_iris::{NameError, PrefixedName},
    read_store::{IriTable, Shape, TermId},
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

/// What a directive says, once all its tokens are taken.
enum Declared {
    Base(Iri<String>),
    Prefix(PrefixLabel<String>, Iri<String>),
    Version,
}

impl Core {
    /// Nothing changes before the last token is taken: more input may have to
    /// arrive, and the prefixes are not part of what a step can undo.
    pub(super) fn directive(&mut self, w: &mut Window, directive: Directive) -> Result<(), Halt> {
        let (declared, dot) = match directive {
            Directive::Base { dot } => {
                let token = w.take()?;
                if token.kind != Kind::Iri {
                    return Err(ReadError::Syntax("base IRI").into());
                }
                let base = self.reference(w, token, self.limits.token_bytes.get())?;
                (Declared::Base(base), dot)
            }
            Directive::Prefix { dot } => {
                let (label, namespace) = self.prefix(w)?;
                (Declared::Prefix(label, namespace), dot)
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
                (Declared::Version, dot)
            }
        };
        if dot {
            self.expect_symbol(w, b'.')?;
        }
        let label = match declared {
            Declared::Version => None,
            Declared::Base(base) => {
                self.prefixes.set_base(base);
                self.forget_names();
                None
            }
            Declared::Prefix(label, namespace) => {
                self.prefixes.declare(label.clone(), namespace)?;
                self.forget_names();
                Some(label)
            }
        };
        let label = label.as_ref().map(PrefixLabel::as_str);
        self.saw_directive(w.number().saturating_sub(1), label)
    }

    /// Names that were read may stand for something else from here on.
    fn forget_names(&mut self) {
        self.iris.forget();
        self.store.table.invalidate();
    }

    /// `prefix: <namespace>`, after the keyword.
    fn prefix(&mut self, w: &mut Window) -> Result<(PrefixLabel<String>, Iri<String>), Halt> {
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
        let prefixes = self.prefixes.map();
        if prefixes.len() == self.limits.prefixes && prefixes.get(label.as_str()).is_none() {
            return Err(ReadError::PrefixLimit {
                limit: self.limits.prefixes,
            }
            .into());
        }
        let token = w.take()?;
        if token.kind != Kind::Iri {
            return Err(ReadError::Syntax("namespace IRI").into());
        }
        let namespace = self.namespace(w, token, &label)?;
        Ok((label, namespace))
    }

    /// The namespace of `label`, if there is room for it among the others.
    fn namespace(
        &mut self,
        w: &Window,
        token: Lexeme,
        label: &PrefixLabel<String>,
    ) -> Result<Iri<String>, Halt> {
        let token_bytes = self.limits.token_bytes.get();
        let room = self.prefixes.room(label)?;
        if room >= token_bytes {
            return self.reference(w, token, token_bytes);
        }
        self.reference(w, token, room).map_err(|halt| match halt {
            Halt::Error(error) if matches!(*error, ReadError::TokenLimit { limit } if limit == room) => {
                self.prefixes.exceeded().into()
            }
            halt => halt,
        })
    }

    /// An IRI reference token as an owned, resolved IRI of at most `most`
    /// bytes.
    fn reference(&mut self, w: &Window, token: Lexeme, most: usize) -> Result<Iri<String>, Halt> {
        self.resolve_into(w, token, String::new(), most)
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
    ///
    /// Inlined, since a file can have a label in every statement.
    #[inline]
    pub(super) fn blank(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
        let id = self.store.vacant();
        let label = w.text(&token);
        self.store.note(label.len());
        self.store.slot_mut(&id).set_labelled(label);
        Ok(id)
    }

    /// An IRI reference or prefixed name, which the caller checked `token` to
    /// be, as a held IRI.
    pub(super) fn iri(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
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
        let most = self.limits.token_bytes.get();
        let bucket = match self.store.table.lookup(token.kind, text) {
            Ok(interned) => {
                self.store.slot_mut(id).set_interned(interned);
                return Ok(());
            }
            Err(bucket) => bucket,
        };
        if let Some((entry, buffer)) = self.store.table.claim(bucket, text) {
            return match self.resolve_into(w, token, buffer, most) {
                Ok(iri) if iri.as_str().len() > IriTable::LONGEST => {
                    self.store.table.unclaim(entry, String::new());
                    self.store.note(iri.as_str().len());
                    self.store.slot_mut(id).set_iri(iri);
                    Ok(())
                }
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
        match self.resolve_into(w, token, buffer, most) {
            Ok(iri) => {
                self.store.note(iri.as_str().len());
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
    /// if it has at most `most` bytes. A failure gives the buffer back.
    fn resolve_into(
        &mut self,
        w: &Window,
        token: Lexeme,
        mut buffer: String,
        most: usize,
    ) -> Result<Iri<String>, (Halt, String)> {
        let text = w.text(&token);
        let longest = self.longest(most, text);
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
                    Err(reference) => match self.resolved(reference, text, longest) {
                        Ok(resolved) => resolved,
                        Err((error, reference)) => return Err((error.into(), reference)),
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
                let prefixes = self.prefixes.map();
                match self
                    .iris
                    .expand(prefixes, name, syntax, buffer, longest.bytes)
                {
                    Ok(iri) => iri,
                    Err((error, buffer)) => {
                        let error = match error {
                            NameError::Expansion(error) => ReadError::Name(error),
                            NameError::Length => longest.exceeded(),
                        };
                        return Err((error.into(), buffer));
                    }
                }
            }
            _ => return Err((ReadError::Syntax("IRI").into(), buffer)),
        };
        if iri.as_str().len() > longest.bytes {
            return Err((longest.exceeded().into(), iri.into_string()));
        }
        Ok(iri)
    }

    pub(super) fn check_iri_size(&self, iri: &str) -> Result<(), ReadError> {
        if iri.len() > self.limits.token_bytes.get() {
            return Err(self.token_limit());
        }
        Ok(())
    }

    pub(super) const fn token_limit(&self) -> ReadError {
        ReadError::TokenLimit {
            limit: self.limits.token_bytes.get(),
        }
    }
}
