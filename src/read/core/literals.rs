//! Quoted literals with their datatypes or language tags, and shorthand
//! numbers and Booleans.

use rdf_structural_model::{BaseDirection, DatatypeOrigin};
use rdf_winnow::{Input, LangDirection, NumericKind, lang_tag};

use super::{Core, Halt};
use crate::{
    RdfVersion, ReadError,
    read::{
        escapes::Escapes,
        lexeme::{Kind, Lexeme},
        window::Window,
    },
    read_store::{Datatype, Shape, TermId},
    read_vocabulary::BuiltinIri,
    text_eq::TextEq,
};

impl Core {
    /// A number or Boolean written without quotes, held with its spelling.
    pub(super) fn shorthand_literal(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
        let datatype = match token.kind {
            Kind::Number(NumericKind::Integer) => BuiltinIri::Integer,
            Kind::Number(NumericKind::Decimal) => BuiltinIri::Decimal,
            Kind::Number(NumericKind::Double) => BuiltinIri::Double,
            Kind::Word if matches!(w.bytes(&token), b"true" | b"false") => BuiltinIri::Boolean,
            _ => return Err(ReadError::Syntax("an object").into()),
        };
        self.check_iri_size(self.vocabulary.get(datatype).as_str())?;
        let id = self.store.vacant();
        let lexical = w.text(&token);
        self.store.note(lexical.len());
        let slot = self.store.slot_mut(&id);
        slot.text_mut().push_str(lexical);
        slot.shape = Shape::Literal {
            datatype: Datatype::Builtin(datatype),
            origin: DatatypeOrigin::Implied,
            language: false,
            direction: None,
        };
        Ok(id)
    }

    /// A quoted string and what may follow it: `^^` and a datatype, or a
    /// language tag.
    pub(super) fn literal(&mut self, w: &mut Window, token: Lexeme) -> Result<TermId, Halt> {
        let id = self.store.vacant();
        let lexical = w.text(&token);
        self.store.note(lexical.len());
        let slot = self.store.slot_mut(&id);
        if token.escaped {
            Escapes::String.decode_into(lexical, slot.text_mut())?;
        } else {
            slot.text_mut().push_str(lexical);
        }
        let next = w.peek()?;
        let shape = match next.kind {
            Kind::Datatype => {
                w.take()?;
                let datatype = w.take()?;
                Shape::Literal {
                    datatype: self.datatype(w, datatype, &id)?,
                    origin: DatatypeOrigin::Written,
                    language: false,
                    direction: None,
                }
            }
            Kind::At => {
                w.take()?;
                let direction = self.language(w, next, &id)?;
                Shape::Literal {
                    datatype: Datatype::Builtin(BuiltinIri::implied_datatype(
                        true,
                        direction.is_some(),
                    )),
                    origin: DatatypeOrigin::Implied,
                    language: true,
                    direction,
                }
            }
            _ => Shape::Literal {
                datatype: Datatype::Builtin(BuiltinIri::XsdString),
                origin: DatatypeOrigin::Implied,
                language: false,
                direction: None,
            },
        };
        self.store.slot_mut(&id).shape = shape;
        Ok(id)
    }

    /// The datatype after `^^`, written into `literal`'s slot; it must not
    /// be a language datatype.
    fn datatype(&mut self, w: &Window, token: Lexeme, literal: &TermId) -> Result<Datatype, Halt> {
        if !matches!(token.kind, Kind::Iri | Kind::Name) {
            return Err(ReadError::Syntax("a datatype").into());
        }
        self.write_iri(w, token, literal)?;
        let iri = self.store.iri_of(self.store.get(literal)).as_str();
        if iri.text_eq(self.vocabulary.get(BuiltinIri::LangString).as_str())
            || iri.text_eq(self.vocabulary.get(BuiltinIri::DirLangString).as_str())
        {
            return Err(ReadError::Syntax("literal datatype").into());
        }
        Ok(Datatype::Custom)
    }

    /// A language tag token, `@` included, checked once here and written
    /// into `literal`'s slot. Returns its base direction.
    fn language(
        &mut self,
        w: &Window,
        token: Lexeme,
        literal: &TermId,
    ) -> Result<Option<BaseDirection>, Halt> {
        let word = w.text(&token);
        self.scratch.clear();
        self.scratch.push_str(word);
        self.scratch.push(' ');
        let (range, direction) = {
            let mut input = Input::new(self.scratch.as_bytes());
            let tag = lang_tag(&mut input).map_err(|_| ReadError::Syntax("language tag"))?;
            if &**input != b" " {
                return Err(ReadError::Syntax("complete language tag").into());
            }
            let start = tag.tag.as_ptr() as usize - self.scratch.as_ptr() as usize;
            (start..start + tag.tag.len(), tag.direction)
        };
        let direction = match direction {
            None => None,
            Some(_) if self.version != RdfVersion::V12 => {
                return Err(ReadError::Unsupported("directional literal in RDF 1.1").into());
            }
            Some(LangDirection::Ltr) => Some(BaseDirection::Ltr),
            Some(LangDirection::Rtl) => Some(BaseDirection::Rtl),
        };
        let tag = &word[range];
        self.tags
            .check(tag)
            .map_err(|_| ReadError::Syntax("language tag"))?;
        self.store.note(tag.len());
        self.store.slot_mut(literal).set_tag(tag);
        Ok(direction)
    }
}
