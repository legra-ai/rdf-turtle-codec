//! Reading comments with what they belong to.

use std::num::NonZeroUsize;

use rdf_canonical_form::{Comment, DocumentPlace};
use tokio::io::AsyncRead;

use super::{TurtleReader, window::Capture};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    /// Keep the comments, for [`Self::take_comments`]. Set this before
    /// reading. At most `limit` bytes of comments may stand between two
    /// tokens; more is [`ReadError::CommentLimit`](crate::ReadError::CommentLimit).
    ///
    /// This makes a copy of the terms of every statement, so it costs time.
    #[must_use]
    pub fn with_comments(mut self, limit: NonZeroUsize) -> Self {
        self.window.capture = Some(Box::new(Capture::new(limit.get())));
        self.core.follow_comments();
        self
    }

    /// The comments whose place is known and that were not taken yet, in the
    /// order of the document. Call it after every item, and after the last
    /// one; then none is missing.
    ///
    /// A comment with a line of its own belongs to what comes next: a
    /// directive, a subject, a property or a value, or the end of the subject
    /// or collection that it is in. A comment at the end of a line belongs to
    /// what stands there. Comments before the first directive belong to the
    /// document, as do those before the first statement if an empty line
    /// follows. A comment inside a triple in brackets belongs to the whole of
    /// it.
    ///
    /// The terms are those of the items: a blank node has the same label.
    #[must_use]
    pub fn take_comments(&mut self) -> Vec<(DocumentPlace, Comment)> {
        self.core
            .trail_mut()
            .map(super::trail::Trail::take)
            .unwrap_or_default()
    }
}
