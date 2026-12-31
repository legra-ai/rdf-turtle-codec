//! Statements, separators, nested property lists and collections.

use super::{Continuation, Core, Emitted, Frame, Halt, NestedParent, Open};
use crate::{
    RdfVersion, ReadError, Syntax,
    read::{
        lexeme::{Kind, Lexeme},
        window::Window,
    },
    read_store::{Shape, TermId},
    read_vocabulary::BuiltinIri,
};

impl Open {
    /// The frame of the innermost structure.
    fn innermost(open: &[Self]) -> Option<&Frame> {
        open.last().map(|open| &open.frame)
    }
}

impl Core {
    /// Semicolons skipped in one step; a longer run takes more steps.
    const SEMICOLONS: usize = 16;

    /// The open graph block's name, as a new holder.
    fn current_graph(&mut self) -> Option<TermId> {
        match &self.graph {
            Some(Some(graph)) => Some(self.store.share(graph)),
            _ => None,
        }
    }

    /// `at` is the closing brace.
    pub(super) fn close_graph(&mut self, at: u64) -> Result<(), Halt> {
        self.closed_graph(at)?;
        if let Some(Some(graph)) = self.graph.take() {
            self.release(graph);
        }
        Ok(())
    }

    /// `at` is the first token of the block.
    pub(super) fn open_graph(&mut self, at: u64, graph: Option<TermId>) -> Result<Emitted, Halt> {
        if self.syntax != Syntax::TriG || self.graph.is_some() {
            return Err(ReadError::Syntax("top-level TriG graph block").into());
        }
        self.opened_graph(at, graph.as_ref())?;
        let declared = graph.as_ref().map(|graph| self.store.share(graph));
        self.graph = Some(graph);
        self.statements += 1;
        Ok(Emitted::Graph(declared))
    }

    /// Build the statement item and act on the separator after it. A
    /// separator that continues a list only records what the next step
    /// resumes.
    pub(super) fn quad(
        &mut self,
        subject: TermId,
        predicate: TermId,
        object: TermId,
        separator: Lexeme,
        at: u64,
    ) -> Result<Emitted, Halt> {
        let graph = self.current_graph();
        if matches!(separator.kind, Kind::Symbol(b'~') | Kind::AnnotationOpen) {
            if self.version != RdfVersion::V12 {
                return Err(ReadError::Unsupported("annotation in RDF 1.1").into());
            }
            let base = [
                self.share(&subject),
                self.share(&predicate),
                self.share(&object),
            ];
            self.next = Some(Continuation::Annotation(base, None));
            self.pending = Some(separator);
            self.opened_nested(at, false)?;
        } else {
            self.finish_statement(&subject, &predicate, separator, at)?;
        }
        Ok(Emitted::Quad([subject, predicate, object], graph))
    }

    pub(super) fn finish_statement(
        &mut self,
        subject: &TermId,
        predicate: &TermId,
        separator: Lexeme,
        at: u64,
    ) -> Result<(), Halt> {
        match separator.kind {
            Kind::Symbol(b',') => {
                let continued = Continuation::Object(self.share(subject), self.share(predicate));
                self.next = Some(continued);
            }
            Kind::Symbol(b';') => {
                self.next = Some(Continuation::PredicateList(self.share(subject)));
            }
            _ => {
                self.ended(at, subject)?;
                self.end_statement(separator, at)?;
            }
        }
        Ok(())
    }

    pub(super) fn end_statement(&mut self, terminator: Lexeme, at: u64) -> Result<(), Halt> {
        match terminator.kind {
            Kind::Symbol(b'.') if self.frames.is_empty() => {}
            Kind::Symbol(b'}') if self.frames.is_empty() && self.graph.is_some() => {
                self.close_graph(at)?;
            }
            Kind::Symbol(b']') => self.close_property_list()?,
            Kind::AnnotationClose => {
                let Some(Frame::Annotation(base)) = self.close() else {
                    return Err(ReadError::Syntax("annotation before closing delimiter").into());
                };
                self.next = Some(Continuation::Annotation(base, None));
            }
            _ => return Err(ReadError::Syntax("statement or list separator").into()),
        }
        Ok(())
    }

    /// After `;`: skip repeated semicolons, then either end the statement
    /// or read the next predicate. `None` when the statement ended or the
    /// step skipped its share of semicolons.
    pub(super) fn predicate_list(
        &mut self,
        w: &mut Window,
        subject: TermId,
    ) -> Result<Option<(TermId, TermId)>, Halt> {
        for _ in 0..Self::SEMICOLONS {
            if !w.peek()?.is_symbol(b';') {
                let next = w.peek()?;
                return match next.kind {
                    Kind::Symbol(b'.' | b'}' | b']') | Kind::AnnotationClose => {
                        let at = w.number();
                        self.ended(at, &subject)?;
                        self.release(subject);
                        let terminator = w.take()?;
                        self.end_statement(terminator, at)?;
                        Ok(None)
                    }
                    Kind::End => {
                        w.take()?;
                        Err(ReadError::Syntax("statement or list separator").into())
                    }
                    _ => {
                        let at = w.number();
                        let predicate = self.predicate(w)?;
                        self.saw_property(at, &subject, &predicate)?;
                        Ok(Some((subject, predicate)))
                    }
                };
            }
            w.take()?;
        }
        self.next = Some(Continuation::PredicateList(subject));
        Ok(None)
    }

    /// The statement `reifier rdf:reifies <<( base )>>`, holding `reifier`.
    pub(super) fn annotation_link(
        &mut self,
        base: &[TermId; 3],
        reifier: TermId,
    ) -> Result<Emitted, Halt> {
        let mut levels = 0;
        let mut object = &base[2];
        loop {
            self.check_triple_term(levels)?;
            levels += 1;
            match self.store.triple_parts(object) {
                Some(inner) => object = &inner[2],
                None => break,
            }
        }
        let triple = [
            self.share(&base[0]),
            self.share(&base[1]),
            self.share(&base[2]),
        ];
        let reifies = self.builtin(BuiltinIri::Reifies)?;
        let term = self.store.hold(Shape::Triple(triple));
        Ok(self.list_item(reifier, reifies, term))
    }

    pub(super) fn start_nested(
        &mut self,
        w: &mut Window,
        open: u8,
        parent: NestedParent,
    ) -> Result<(), Halt> {
        self.check_open()?;
        // The bracket has been taken.
        let at = w.number().saturating_sub(1);
        if open == b'[' {
            let blank = self.anonymous_blank()?;
            self.opened(at, &parent, &blank)?;
            self.next = Some(Continuation::Predicate(self.share(&blank)));
            self.open(Frame::PropertyList { blank, parent })?;
        } else if w.peek_object()?.is_symbol(b')') {
            w.take()?;
            let nil = self.builtin(BuiltinIri::Nil)?;
            self.opened(at, &parent, &nil)?;
            self.next = Some(Continuation::ReturnValue(parent, nil));
        } else {
            let cell = self.anonymous_blank()?;
            self.opened(at, &parent, &cell)?;
            let head = self.share(&cell);
            self.next = Some(Continuation::CollectionMember);
            self.open(Frame::Collection { head, cell, parent })?;
        }
        Ok(())
    }

    /// A bracket that is a value or a subject opened, for the node `value`.
    fn opened(&mut self, at: u64, parent: &NestedParent, value: &TermId) -> Result<(), Halt> {
        match parent {
            NestedParent::Object(subject, predicate) => {
                self.opened_value(at, (subject, Some(predicate), value))
            }
            NestedParent::CollectionMember => {
                let cell = self.share_cell()?;
                let seen = self.opened_value(at, (&cell, None, value));
                self.release(cell);
                seen
            }
            _ => self.saw_subject(at, value),
        }
    }

    pub(super) fn saw_member(&mut self, at: u64, member: &TermId) -> Result<(), Halt> {
        let cell = self.share_cell()?;
        let seen = self.saw_value(at, (&cell, None, member));
        self.release(cell);
        seen
    }

    pub(super) fn closed_member(&mut self, at: u64, member: &TermId) -> Result<(), Halt> {
        let cell = self.share_cell()?;
        let seen = self.closed_value(at, (&cell, None, member));
        self.release(cell);
        seen
    }

    fn ended_collection(&mut self, at: u64) -> Result<(), Halt> {
        let cell = self.share_cell()?;
        let seen = self.ended(at, &cell);
        self.release(cell);
        seen
    }

    /// The open cell of the innermost collection.
    fn share_cell(&mut self) -> Result<TermId, Halt> {
        let Some(Frame::Collection { cell, .. }) = Open::innermost(&self.frames) else {
            return Err(ReadError::Syntax("collection member context").into());
        };
        Ok(self.store.share(cell))
    }

    pub(super) fn close_property_list(&mut self) -> Result<(), Halt> {
        let Some(Frame::PropertyList { blank, parent }) = self.close() else {
            return Err(ReadError::Syntax("property list before closing bracket").into());
        };
        self.next = Some(Continuation::ReturnValue(parent, blank));
        Ok(())
    }

    pub(super) fn end_standalone_property_list(
        &mut self,
        w: &mut Window,
        subject: &TermId,
    ) -> Result<bool, Halt> {
        let in_graph = self.graph.is_some();
        let closes_graph = match w.peek()?.kind {
            Kind::Symbol(b'.') => false,
            Kind::Symbol(b'}') if in_graph => true,
            _ => return Ok(false),
        };
        let at = w.number();
        self.ended(at, subject)?;
        if closes_graph {
            self.close_graph(at)?;
        }
        w.take()?;
        Ok(true)
    }

    pub(super) fn collection_first(&mut self, value: TermId) -> Result<Emitted, Halt> {
        let Some(Frame::Collection { cell, .. }) = Open::innermost(&self.frames) else {
            return Err(ReadError::Syntax("collection member context").into());
        };
        let subject = self.store.share(cell);
        let predicate = self.builtin(BuiltinIri::First)?;
        self.next = Some(Continuation::CollectionRest);
        Ok(self.list_item(subject, predicate, value))
    }

    pub(super) fn collection_rest(&mut self, w: &mut Window) -> Result<Emitted, Halt> {
        let predicate = self.builtin(BuiltinIri::Rest)?;
        let (cell, rest) = match w.peek_object()?.kind {
            Kind::Symbol(b')') => {
                self.ended_collection(w.number())?;
                w.take()?;
                let Some(Frame::Collection { head, cell, parent }) = self.close() else {
                    return Err(ReadError::Syntax("collection before closing parenthesis").into());
                };
                let nil = self.builtin(BuiltinIri::Nil)?;
                self.next = Some(Continuation::ReturnValue(parent, head));
                (cell, nil)
            }
            Kind::Iri
            | Kind::Name
            | Kind::Blank
            | Kind::Word
            | Kind::Number(_)
            | Kind::String
            | Kind::AnonymousBlank
            | Kind::TripleOpen
            | Kind::ReifiedOpen
            | Kind::Symbol(b'[' | b'(') => {
                let next = self.anonymous_blank()?;
                let shared = self.share(&next);
                let Some(Frame::Collection { cell, .. }) =
                    self.frames.last_mut().map(|open| &mut open.frame)
                else {
                    return Err(ReadError::Syntax("collection continuation").into());
                };
                self.next = Some(Continuation::CollectionMember);
                (std::mem::replace(cell, shared), next)
            }
            _ => {
                w.take()?;
                return Err(ReadError::Syntax("collection member or closing parenthesis").into());
            }
        };
        Ok(self.list_item(cell, predicate, rest))
    }

    /// A statement of the open graph block, holding its three terms.
    pub(super) fn list_item(
        &mut self,
        subject: TermId,
        predicate: TermId,
        object: TermId,
    ) -> Emitted {
        let graph = self.current_graph();
        Emitted::Quad([subject, predicate, object], graph)
    }
}
