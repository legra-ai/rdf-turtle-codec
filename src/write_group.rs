//! Predicate and object lists across consecutive statements.
//!
//! The writer leaves the last statement open so that the next one can
//! continue it with `,` (same subject and predicate) or `;` (same subject),
//! and leaves a named graph block open while its graph repeats. Only reused
//! strings are retained, so grouping allocates nothing once warm.

use rdf_structural_model::{BlankNodeId, GraphName, Subject};

use crate::text_eq::TextEq;

/// The node kinds that can name a subject or a graph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NodeKind {
    Iri,
    Blank,
}

/// A borrowed subject or graph name, compared by kind, scope and text.
#[derive(Clone, Copy)]
pub(super) struct NodeRef<'a> {
    kind: NodeKind,
    /// The blank node scope; empty for an IRI.
    scope: &'a str,
    text: &'a str,
}

impl<'a> NodeRef<'a> {
    pub(super) fn subject(subject: &'a Subject) -> Self {
        match subject {
            Subject::Iri(iri) => Self::iri(iri.as_str()),
            Subject::BlankNode(blank) => Self::blank(blank),
            Subject::Extension(never) => match *never {},
        }
    }

    /// The named graph, or `None` for the default graph.
    pub(super) fn graph(graph: &'a GraphName) -> Option<Self> {
        match graph {
            GraphName::Default => None,
            GraphName::Iri(iri) => Some(Self::iri(iri.as_str())),
            GraphName::BlankNode(blank) => Some(Self::blank(blank)),
            GraphName::Extension(never) => match *never {},
        }
    }

    fn iri(text: &'a str) -> Self {
        Self {
            kind: NodeKind::Iri,
            scope: "",
            text,
        }
    }

    // Equal labels of different scopes are different nodes, so the scope
    // takes part in the comparison.
    fn blank(blank: &'a BlankNodeId) -> Self {
        Self {
            kind: NodeKind::Blank,
            scope: blank.scope().as_str(),
            text: blank.label(),
        }
    }
}

/// An owned [`NodeRef`] whose buffers are reused.
struct NodeKey {
    kind: NodeKind,
    scope: String,
    text: String,
}

impl NodeKey {
    const fn new() -> Self {
        Self {
            kind: NodeKind::Iri,
            scope: String::new(),
            text: String::new(),
        }
    }

    #[inline(always)]
    fn is(&self, node: NodeRef<'_>) -> bool {
        self.kind == node.kind && self.text.text_eq(node.text) && self.scope.text_eq(node.scope)
    }

    #[inline(always)]
    fn set(&mut self, node: NodeRef<'_>) {
        self.kind = node.kind;
        self.scope.clear();
        if !node.scope.is_empty() {
            self.scope.push_str(node.scope);
        }
        self.text.clear();
        self.text.push_str(node.text);
    }
}

/// How the next statement continues the open one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Join {
    /// Same graph, subject and predicate: write `, object`.
    Object,
    /// Same graph and subject: write `; predicate object`.
    Predicate,
    /// Same named graph, new subject: end the statement inside the block.
    Subject,
    /// Close what is open and start afresh.
    Fresh,
}

impl Join {
    /// The text that ends the open statement and starts the next term.
    pub(super) fn separator(self) -> &'static str {
        match self {
            Self::Object => " , ",
            Self::Predicate => " ;\n    ",
            Self::Subject => " .\n  ",
            // A fresh statement starts after the group's closing text.
            Self::Fresh => "",
        }
    }
}

/// Where the open statement lives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Open {
    Nothing,
    DefaultGraph,
    NamedGraph,
}

/// The open statement: its graph, subject and predicate.
pub(super) struct StatementGroup {
    open: Open,
    graph: NodeKey,
    subject: NodeKey,
    predicate: String,
}

impl StatementGroup {
    pub(super) const fn new() -> Self {
        Self {
            open: Open::Nothing,
            graph: NodeKey::new(),
            subject: NodeKey::new(),
            predicate: String::new(),
        }
    }

    #[inline(always)]
    pub(super) fn join(
        &self,
        graph: Option<NodeRef<'_>>,
        subject: NodeRef<'_>,
        predicate: &str,
    ) -> Join {
        let same_graph = match (self.open, graph) {
            (Open::DefaultGraph, None) => true,
            (Open::NamedGraph, Some(graph)) => self.graph.is(graph),
            _ => false,
        };
        if !same_graph {
            Join::Fresh
        } else if !self.subject.is(subject) {
            match self.open {
                Open::NamedGraph => Join::Subject,
                _ => Join::Fresh,
            }
        } else if !self.predicate.text_eq(predicate) {
            Join::Predicate
        } else {
            Join::Object
        }
    }

    /// The text that closes whatever is open.
    pub(super) fn closing(&self) -> &'static str {
        match self.open {
            Open::Nothing => "",
            Open::DefaultGraph => " .\n",
            Open::NamedGraph => " . }\n",
        }
    }

    /// Record a statement that was written, as `join` continued it, and
    /// left open. Only the parts that changed are copied.
    #[inline(always)]
    pub(super) fn record(
        &mut self,
        join: Join,
        graph: Option<NodeRef<'_>>,
        subject: NodeRef<'_>,
        predicate: &str,
    ) {
        match join {
            Join::Object => return,
            Join::Predicate => {}
            Join::Subject => self.subject.set(subject),
            Join::Fresh => {
                match graph {
                    None => self.open = Open::DefaultGraph,
                    Some(graph) => {
                        self.open = Open::NamedGraph;
                        self.graph.set(graph);
                    }
                }
                self.subject.set(subject);
            }
        }
        self.predicate.clear();
        self.predicate.push_str(predicate);
    }

    /// Record that the written item closed everything.
    pub(super) fn close(&mut self) {
        self.open = Open::Nothing;
    }
}
