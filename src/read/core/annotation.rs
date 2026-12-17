//! RDF 1.2 annotations: `~ reifier` and `{| ... |}` after a statement.

use super::{Continuation, Core, Emitted, Frame, Halt};
use crate::{
    read::{lexeme::Kind, window::Window},
    read_store::TermId,
};

impl Core {
    /// Read what follows an annotated statement: a reifier, an annotation
    /// block, or the separator that ends the annotations.
    pub(super) fn annotation(
        &mut self,
        w: &mut Window,
        base: [TermId; 3],
        previous: Option<TermId>,
    ) -> Result<Option<Emitted>, Halt> {
        let token = match self.pending.take() {
            Some(token) => token,
            None => w.take_separator()?,
        };
        match token.kind {
            Kind::Symbol(b'~') => {
                if let Some(previous) = previous {
                    self.release(previous);
                }
                let next = w.peek()?;
                let reifier = if matches!(
                    next.kind,
                    Kind::Iri | Kind::Name | Kind::Blank | Kind::Word | Kind::AnonymousBlank
                ) {
                    let token = w.take()?;
                    self.subject(w, token)?
                } else {
                    self.anonymous_blank()?
                };
                let link_reifier = self.share(&reifier);
                let item = self.annotation_link(&base, link_reifier)?;
                self.next = Some(Continuation::Annotation(base, Some(reifier)));
                Ok(Some(item))
            }
            Kind::AnnotationOpen => {
                if self.frames.len() == Self::MAX_NESTING_DEPTH {
                    return Err(self.nesting_limit());
                }
                let (reifier, link) = if let Some(reifier) = previous {
                    (reifier, None)
                } else {
                    let reifier = self.anonymous_blank()?;
                    let link_reifier = self.share(&reifier);
                    let link = self.annotation_link(&base, link_reifier)?;
                    (reifier, Some(link))
                };
                self.frames.push(Frame::Annotation(base));
                self.next = Some(Continuation::Predicate(reifier));
                Ok(link)
            }
            _ => {
                if let Some(previous) = previous {
                    self.release(previous);
                }
                let [subject, predicate, object] = base;
                let finished = self.finish_statement(&subject, &predicate, token);
                self.release(subject);
                self.release(predicate);
                self.release(object);
                finished.map(|()| None)
            }
        }
    }
}
