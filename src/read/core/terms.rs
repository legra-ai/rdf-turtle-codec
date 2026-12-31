//! Subjects, predicates, objects, reified triples and RDF 1.2 triple terms.

use super::{Continuation, Core, Emitted, Frame, Halt, NestedParent};
use crate::{
    RdfVersion, ReadError,
    read::{
        lexeme::{Kind, Lexeme},
        window::Window,
    },
    read_store::{Shape, TermId},
    read_vocabulary::BuiltinIri,
};

impl Core {
    pub(super) fn builtin(&mut self, builtin: BuiltinIri) -> Result<TermId, Halt> {
        self.check_iri_size(self.vocabulary.get(builtin).as_str())?;
        Ok(self.store.builtin(builtin))
    }

    /// A token of another kind than its place takes.
    #[cold]
    #[inline(never)]
    fn expected(term: &'static str) -> Halt {
        ReadError::Syntax(term).into()
    }

    pub(super) fn predicate(&mut self, w: &mut Window) -> Result<TermId, Halt> {
        let token = w.take()?;
        if token.kind == Kind::Word && w.bytes(&token) == b"a" {
            return self.builtin(BuiltinIri::Type);
        }
        match token.kind {
            Kind::Iri | Kind::Name => self.iri(w, token),
            _ => Err(Self::expected("a predicate")),
        }
    }

    pub(super) fn subject(&mut self, w: &Window, token: Lexeme) -> Result<TermId, Halt> {
        self.node(w, token, "a subject")
    }

    /// An IRI or a blank node; `expected` names it if it is something else.
    #[inline]
    pub(super) fn node(
        &mut self,
        w: &Window,
        token: Lexeme,
        expected: &'static str,
    ) -> Result<TermId, Halt> {
        match token.kind {
            Kind::AnonymousBlank => self.anonymous_blank(),
            Kind::Blank => self.blank(w, token),
            Kind::Iri | Kind::Name => self.iri(w, token),
            _ => Err(Self::expected(expected)),
        }
    }

    pub(super) fn object(&mut self, w: &mut Window, token: Lexeme) -> Result<TermId, Halt> {
        match token.kind {
            Kind::TripleOpen => self.triple_term(w, 0),
            _ => self.atomic_object(w, token),
        }
    }

    pub(super) fn atomic_object(&mut self, w: &mut Window, token: Lexeme) -> Result<TermId, Halt> {
        match token.kind {
            Kind::String => self.literal(w, token),
            Kind::AnonymousBlank => self.anonymous_blank(),
            Kind::Blank => self.blank(w, token),
            Kind::Number(_) | Kind::Word => self.shorthand_literal(w, token),
            Kind::Iri | Kind::Name => self.iri(w, token),
            _ => Err(Self::expected("an object")),
        }
    }

    pub(super) fn start_reified(&mut self, parent: NestedParent) -> Result<(), Halt> {
        if self.version != RdfVersion::V12 {
            return Err(ReadError::Unsupported("reified triple in RDF 1.1").into());
        }
        self.check_open()?;
        // The triple becomes a triple term, the object of `rdf:reifies`.
        self.check_triple_term(0)?;
        self.open(Frame::Reified(parent))?;
        self.next = Some(Continuation::ReifiedSubject);
        Ok(())
    }

    pub(super) fn reified_object(
        &mut self,
        w: &mut Window,
        subject: TermId,
    ) -> Result<Option<Emitted>, Halt> {
        let predicate = self.predicate(w)?;
        let token = w.take_object()?;
        if token.kind == Kind::ReifiedOpen {
            self.start_reified(NestedParent::ReifiedObject(subject, predicate))?;
            return Ok(None);
        }
        let object = match token.kind {
            // Inside the triple term that the reified triple becomes.
            Kind::TripleOpen => self.triple_term(w, 1)?,
            _ => self.atomic_object(w, token)?,
        };
        self.finish_reified(w, subject, predicate, object).map(Some)
    }

    pub(super) fn finish_reified(
        &mut self,
        w: &mut Window,
        subject: TermId,
        predicate: TermId,
        object: TermId,
    ) -> Result<Emitted, Halt> {
        let token = w.take()?;
        let reifier = if token.is_symbol(b'~') {
            let token = w.take()?;
            if token.kind == Kind::ReifiedClose {
                self.anonymous_blank()?
            } else {
                let reifier = self.node(w, token, "a reifier")?;
                if w.take()?.kind != Kind::ReifiedClose {
                    return Err(ReadError::Syntax("reified triple closing delimiter").into());
                }
                reifier
            }
        } else if token.kind == Kind::ReifiedClose {
            self.anonymous_blank()?
        } else {
            return Err(ReadError::Syntax("reifier or reified triple closing delimiter").into());
        };
        let reifies = self.builtin(BuiltinIri::Reifies)?;
        let Some(Frame::Reified(parent)) = self.close() else {
            return Err(ReadError::Syntax("reified triple context").into());
        };
        self.next = Some(Continuation::ReturnValue(parent, self.share(&reifier)));
        let triple = self.store.hold(Shape::Triple([subject, predicate, object]));
        Ok(self.list_item(reifier, reifies, triple))
    }

    /// The triple term after its `<<(`, inside `outer` other triple terms.
    fn triple_term(&mut self, w: &mut Window, outer: usize) -> Result<TermId, Halt> {
        if self.version != RdfVersion::V12 {
            return Err(ReadError::Unsupported("triple term in RDF 1.1").into());
        }
        // bounded: the nesting limit of triple terms.
        let mut frames = Vec::new();
        let mut object = loop {
            self.check_triple_term(outer + frames.len())?;
            let token = w.take()?;
            let subject = self.subject(w, token)?;
            let predicate = self.predicate(w)?;
            let bytes = self.store.text_bytes(&subject) + self.store.text_bytes(&predicate);
            self.hold(bytes)?;
            frames.push((subject, predicate, bytes));
            let token = w.take_object()?;
            if token.kind != Kind::TripleOpen {
                break self.atomic_object(w, token)?;
            }
        };
        while let Some((subject, predicate, bytes)) = frames.pop() {
            self.held_bytes -= bytes;
            let close = w.take_triple_close()?;
            if close.kind != Kind::TripleClose {
                return Err(if close.is_symbol(b')') {
                    ReadError::Syntax("contiguous triple term closing delimiter")
                } else {
                    ReadError::Syntax("required punctuation")
                }
                .into());
            }
            object = self.store.hold(Shape::Triple([subject, predicate, object]));
        }
        Ok(object)
    }

    pub(super) fn expect_symbol(&mut self, w: &mut Window, symbol: u8) -> Result<(), Halt> {
        if !w.take()?.is_symbol(symbol) {
            return Err(ReadError::Syntax("required punctuation").into());
        }
        Ok(())
    }
}
