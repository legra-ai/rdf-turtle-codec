//! Anonymous nodes written as `[ … ]` while their properties arrive.
//!
//! The writer keeps one predicate per open node, so a node may have any
//! number of properties. The strings are reused between nodes.

use crate::text_eq::TextEq;

/// One open `[`.
#[derive(Default)]
struct Level {
    /// The predicate of the last property; meaningless while `empty`.
    // bounded: one IRI, capped by the writer's item limit.
    predicate: String,
    empty: bool,
}

/// The anonymous nodes that are open, outermost first.
#[derive(Default)]
pub(super) struct AnonymousNodes {
    // bounded: at most the writer's nesting limit, of which the first `open` are in use.
    levels: Vec<Level>,
    open: usize,
}

/// How the next property continues the innermost open node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Continuation {
    /// The node's first property.
    First,
    /// Same predicate: write `, object`.
    Object,
    /// Another predicate: write `; predicate object`.
    Predicate,
}

impl Continuation {
    pub(super) fn separator(self) -> &'static str {
        match self {
            Self::First => "",
            Self::Object => " , ",
            Self::Predicate => " ; ",
        }
    }
}

impl AnonymousNodes {
    pub(super) const fn is_open(&self) -> bool {
        self.open > 0
    }

    /// How many nodes are open inside one another.
    pub(super) const fn count(&self) -> usize {
        self.open
    }

    /// How a property with `predicate` continues the innermost node, or
    /// `None` when no node is open.
    pub(super) fn continuation(&self, predicate: &str) -> Option<Continuation> {
        let level = self.levels[..self.open].last()?;
        Some(if level.empty {
            Continuation::First
        } else if level.predicate.text_eq(predicate) {
            Continuation::Object
        } else {
            Continuation::Predicate
        })
    }

    /// Record a property that was written in the innermost node.
    pub(super) fn record(&mut self, predicate: &str) {
        let Some(level) = self.levels[..self.open].last_mut() else {
            return;
        };
        if level.empty || !level.predicate.text_eq(predicate) {
            level.predicate.clear();
            level.predicate.push_str(predicate);
        }
        level.empty = false;
    }

    /// Record a `[`.
    pub(super) fn begin(&mut self) {
        if self.open == self.levels.len() {
            self.levels.push(Level::default());
        }
        self.levels[self.open].empty = true;
        self.open += 1;
    }

    /// The text that ends the innermost node.
    pub(super) fn closing(&self) -> &'static str {
        match self.levels[..self.open].last() {
            Some(Level { empty: true, .. }) => "]",
            _ => " ]",
        }
    }

    /// Record a `]`; the caller checked that a node is open.
    pub(super) fn end(&mut self) {
        self.open -= 1;
    }
}
