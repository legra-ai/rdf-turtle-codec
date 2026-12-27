//! Named graphs in a document.

use rdf_canonical_form::{GraphBlock, GraphPlace};

use super::{DocumentWriter, comments::Notes, layout::Layout};

impl DocumentWriter<'_> {
    /// Open the block of a named graph. The subjects that follow are in it.
    ///
    /// Write the default graph first. Only [`Self::comment_at_end`] can follow
    /// the last graph.
    pub fn begin_graph(&mut self, graph: &GraphBlock) {
        if self.has_text {
            self.text.end_line();
        }
        self.has_text = true;
        let above = graph.comments(GraphPlace::Above);
        let notes = Notes::new(above, graph.comments(GraphPlace::Line));
        self.above_subject(notes.above);
        let name = self.terms.name(graph.name());
        self.text.push("GRAPH ");
        self.text.push(&name);
        self.text.push(" {");
        if let Some(comment) = notes.beside {
            self.beside(comment);
        }
        self.text.end_line();
        self.text.set_base(Layout::INDENT);
        self.is_first = true;
        self.is_detached = false;
    }

    /// Close the block, with the comments at its end. An empty graph has a
    /// block with nothing in it.
    pub fn end_graph(&mut self, graph: &GraphBlock) {
        for comment in graph.comments(GraphPlace::End) {
            self.comment_at_end(comment);
        }
        self.text.set_base(0);
        self.text.push("}");
        self.text.end_line();
        self.is_first = false;
        self.is_detached = false;
    }
}
