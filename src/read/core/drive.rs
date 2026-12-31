//! The step loop: resume the continuation or start a statement.

use super::{Continuation, Core, Emitted, Halt, NestedParent, names::Directive};
use crate::{
    ReadError,
    read::{lexeme::Kind, window::Window},
};

impl Core {
    /// Parse until the next item; `None` at a successful end.
    ///
    /// Unless `speculative`, each iteration first checks that the window
    /// holds a whole step and pauses otherwise, so it never stalls. A
    /// speculative one pauses after each step, so that a later one that stalls
    /// does not undo it.
    pub(in crate::read) fn parse_item(
        &mut self,
        w: &mut Window,
        speculative: bool,
    ) -> Result<Option<Emitted>, Halt> {
        loop {
            if !speculative && !w.ready() {
                return Err(Halt::Pause);
            }
            if let Some(next) = self.next.take() {
                if let Some(item) = self.resume(w, next)? {
                    return Ok(Some(item));
                }
            } else if let Some(item) = self.statement(w)? {
                return Ok(item);
            }
            if speculative {
                return Err(Halt::Pause);
            }
        }
    }

    /// Start a statement, a graph block or a directive at the top level.
    /// `Some(None)` is the end of input.
    fn statement(&mut self, w: &mut Window) -> Result<Option<Option<Emitted>>, Halt> {
        let at = w.number();
        let token = w.take()?;
        match token.kind {
            Kind::End if self.graph.is_none() => {
                self.finished(at)?;
                return Ok(Some(None));
            }
            Kind::End => return Err(ReadError::Syntax("closing graph brace").into()),
            Kind::Symbol(b'}') if self.graph.is_some() => self.close_graph(at)?,
            Kind::Symbol(b'{') => return self.open_graph(at, None).map(|item| Some(Some(item))),
            Kind::ReifiedOpen => {
                self.statements += 1;
                self.start_reified(NestedParent::Subject {
                    optional_predicates: true,
                })?;
            }
            Kind::Symbol(open @ (b'[' | b'(')) => {
                self.statements += 1;
                self.start_nested(
                    w,
                    open,
                    NestedParent::Subject {
                        optional_predicates: open == b'[',
                    },
                )?;
            }
            Kind::Word if w.text(&token).eq_ignore_ascii_case("GRAPH") => {
                let label = w.take()?;
                let graph = self.node(w, label, "a graph name")?;
                self.expect_symbol(w, b'{')?;
                return self
                    .open_graph(at, Some(graph))
                    .map(|item| Some(Some(item)));
            }
            Kind::At | Kind::Word if Directive::of(w.text(&token)).is_some() => {
                if self.graph.is_some() {
                    return Err(ReadError::Syntax("directive outside graph block").into());
                }
                let directive = Directive::of(w.text(&token)).expect("a directive");
                self.directive(w, directive)?;
            }
            _ => {
                let subject = self.subject(w, token)?;
                if w.peek()?.is_symbol(b'{') {
                    w.take()?;
                    return self
                        .open_graph(at, Some(subject))
                        .map(|item| Some(Some(item)));
                }
                self.statements += 1;
                self.saw_subject(at, &subject)?;
                self.next = Some(Continuation::Predicate(subject));
            }
        }
        Ok(None)
    }

    /// Resume `next`; `None` when the step emitted nothing.
    fn resume(&mut self, w: &mut Window, next: Continuation) -> Result<Option<Emitted>, Halt> {
        let (subject, predicate) = match next {
            Continuation::Annotation(base, reifier) => return self.annotation(w, base, reifier),
            Continuation::Predicate(subject) => {
                let at = w.number();
                let predicate = self.predicate(w)?;
                self.saw_property(at, &subject, &predicate)?;
                (subject, predicate)
            }
            Continuation::PredicateList(subject) => match self.predicate_list(w, subject)? {
                Some(pair) => pair,
                None => return Ok(None),
            },
            Continuation::Object(subject, predicate) => (subject, predicate),
            Continuation::ReturnValue(NestedParent::Object(subject, predicate), value) => {
                let at = w.number().saturating_sub(1);
                self.closed_value(at, (&subject, Some(&predicate), &value))?;
                let at = w.number();
                let separator = w.take_separator()?;
                let item = self.quad(subject, predicate, value, separator, at)?;
                return Ok(Some(item));
            }
            Continuation::ReturnValue(
                NestedParent::Subject {
                    optional_predicates,
                },
                value,
            ) => {
                if optional_predicates && self.end_standalone_property_list(w, &value)? {
                    self.release(value);
                    return Ok(None);
                }
                let at = w.number();
                self.saw_subject(at.saturating_sub(1), &value)?;
                let predicate = self.predicate(w)?;
                self.saw_property(at, &value, &predicate)?;
                (value, predicate)
            }
            Continuation::ReturnValue(NestedParent::CollectionMember, value) => {
                let at = w.number().saturating_sub(1);
                self.closed_member(at, &value)?;
                return self.collection_first(value).map(Some);
            }
            Continuation::ReifiedSubject => {
                let token = w.take()?;
                if token.kind == Kind::ReifiedOpen {
                    self.start_reified(NestedParent::ReifiedSubject)?;
                    return Ok(None);
                }
                let subject = self.subject(w, token)?;
                return self.reified_object(w, subject);
            }
            Continuation::ReturnValue(NestedParent::ReifiedSubject, subject) => {
                return self.reified_object(w, subject);
            }
            Continuation::ReturnValue(NestedParent::ReifiedObject(subject, predicate), value) => {
                return self.finish_reified(w, subject, predicate, value).map(Some);
            }
            Continuation::CollectionMember => {
                let at = w.number();
                let member = w.take_object()?;
                if let Kind::Symbol(open @ (b'[' | b'(')) = member.kind {
                    self.start_nested(w, open, NestedParent::CollectionMember)?;
                    return Ok(None);
                }
                if member.kind == Kind::ReifiedOpen {
                    self.opened_nested(at, true)?;
                    self.start_reified(NestedParent::CollectionMember)?;
                    return Ok(None);
                }
                let member = self.object(w, member)?;
                self.saw_member(at, &member)?;
                return self.collection_first(member).map(Some);
            }
            Continuation::CollectionRest => return self.collection_rest(w).map(Some),
        };
        let at = w.number();
        let object = w.take_object()?;
        if let Kind::Symbol(open @ (b'[' | b'(')) = object.kind {
            self.start_nested(w, open, NestedParent::Object(subject, predicate))?;
            return Ok(None);
        }
        if object.kind == Kind::ReifiedOpen {
            self.opened_nested(at, true)?;
            self.start_reified(NestedParent::Object(subject, predicate))?;
            return Ok(None);
        }
        let object = self.object(w, object)?;
        self.saw_value(at, (&subject, Some(&predicate), &object))?;
        let at = w.number();
        let separator = w.take_separator()?;
        self.quad(subject, predicate, object, separator, at)
            .map(Some)
    }
}
