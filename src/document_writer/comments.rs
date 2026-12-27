//! Comments in a document.

use std::collections::{BTreeMap, BTreeSet};

use rdf_canonical_form::{Comment, NodeId, PropertyComments, SubjectTree, Value};

use super::DocumentWriter;

/// The comments at one value, one member or one property, by where they are
/// written.
pub(super) struct Notes<'t> {
    // bounded: both by the comments of one subject.
    /// Each on a line of its own, above.
    pub(super) above: Vec<&'t Comment>,
    /// At the end of the line.
    pub(super) beside: Option<&'t Comment>,
}

impl<'t> Notes<'t> {
    /// Only one comment, and only one line, can end a line. Others go above
    /// it, so that none becomes a part of another.
    pub(super) fn new(
        above: impl IntoIterator<Item = &'t Comment>,
        line: impl IntoIterator<Item = &'t Comment>,
    ) -> Self {
        let mut above: Vec<_> = above.into_iter().collect();
        let line: Vec<_> = line.into_iter().collect();
        let beside = match line[..] {
            [only] if !only.text().contains(BREAKS) => Some(only),
            _ => {
                above.extend(line);
                None
            }
        };
        Self { above, beside }
    }

    /// Those at the value at this place, and above a node that is the value.
    pub(super) fn of_value(
        tree: &'t SubjectTree,
        comments: Option<&'t PropertyComments>,
        at: usize,
        value: &Value,
    ) -> Self {
        let own = comments.and_then(|it| it.value(at));
        let above = own.map_or(&[][..], |it| it.above());
        let line = own.map_or(&[][..], |it| it.line());
        Self::new(above.iter().chain(tree.above(value)), line)
    }
}

/// What ends a line of a comment.
const BREAKS: [char; 2] = ['\n', '\r'];

/// Questions about the comments of a tree.
pub(super) trait Commented {
    /// The comments above a node that is nested as this value.
    fn above(&self, value: &Value) -> &[Comment];

    /// Whether anything in the brackets of `node` has a comment, not counting
    /// the nodes nested in it.
    fn has_inside(&self, node: NodeId) -> bool;
}

impl Commented for SubjectTree {
    fn above(&self, value: &Value) -> &[Comment] {
        match value {
            Value::Node(node) => self.comments(*node).map_or(&[], |it| it.above()),
            _ => &[],
        }
    }

    fn has_inside(&self, node: NodeId) -> bool {
        self.comments(node).is_some_and(|it| {
            let mut properties = 0..self.properties(node).len();
            !it.end().is_empty() || properties.any(|at| it.property(at).is_some())
        })
    }
}

/// The comments of the prefix declarations, by namespace.
#[derive(Debug, Default)]
pub struct PrefixComments {
    // bounded: by the caller, who adds them.
    namespaces: BTreeMap<String, (Vec<Comment>, Vec<Comment>)>,
}

impl PrefixComments {
    /// No comments.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            namespaces: BTreeMap::new(),
        }
    }

    /// Add a comment that stands above a declaration.
    pub fn add_above(&mut self, namespace: String, comment: Comment) {
        self.namespaces
            .entry(namespace)
            .or_default()
            .0
            .push(comment);
    }

    /// Add a comment at the end of the line of a declaration.
    pub fn add_line(&mut self, namespace: String, comment: Comment) {
        self.namespaces
            .entry(namespace)
            .or_default()
            .1
            .push(comment);
    }

    /// Take the comments of the namespaces that the text of `writer` does not
    /// use so far, in the order of their source. Their declarations are not
    /// written, so they belong at the top of the document.
    #[must_use]
    pub fn take_unused(&mut self, writer: &DocumentWriter<'_>) -> Vec<Comment> {
        let used = writer.terms.used().map(|it| it.namespace().as_str());
        // bounded: some of the declared prefixes.
        let used: BTreeSet<&str> = used.collect();
        let mut unused = Vec::new();
        for (namespace, (above, line)) in &mut self.namespaces {
            if !used.contains(namespace.as_str()) {
                unused.append(above);
                unused.append(line);
            }
        }
        unused.sort_by_key(|comment| comment.position().byte_offset());
        unused
    }

    pub(super) fn notes(&self, namespace: &str) -> Notes<'_> {
        let comments = self.namespaces.get(namespace);
        comments.map_or_else(
            || Notes::new(&[], &[]),
            |(above, line)| Notes::new(above, line),
        )
    }
}

/// Writes the comments at the top of a document, one after another. Between
/// two of them there is an empty line if the source has one.
#[derive(Debug, Default)]
pub struct StartComments {
    is_detached: bool,
    comments: u64,
}

impl StartComments {
    /// None yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            is_detached: false,
            comments: 0,
        }
    }

    /// The text for one more.
    #[must_use]
    pub fn add(&mut self, comment: &Comment) -> String {
        let space = if self.is_detached { "\n" } else { "" };
        self.is_detached = comment.is_detached();
        self.comments += 1;
        [space, &DocumentWriter::comment_lines(comment)].concat()
    }

    /// The text for the comments of prefixes that the document does not
    /// declare. Each of them stands alone.
    #[must_use]
    pub fn add_unused(&mut self, comments: &[Comment]) -> String {
        let mut text = String::new();
        for comment in comments {
            self.is_detached = self.comments > 0;
            text.push_str(&self.add(comment));
            self.is_detached = true;
        }
        text
    }

    /// The text between the last one and the `header`, or the `body` if the
    /// document has no header.
    #[must_use]
    pub const fn end(&self, header: &str, has_body: bool) -> &'static str {
        let is_above_subject = header.is_empty() && has_body;
        let is_above_prefix = !header.is_empty() && self.is_detached;
        if self.comments > 0 && (is_above_subject || is_above_prefix) {
            "\n"
        } else {
            ""
        }
    }

    /// How many were written.
    #[must_use]
    pub const fn comments(&self) -> u64 {
        self.comments
    }
}

impl DocumentWriter<'_> {
    /// A comment as lines of the document, each with its line break. A
    /// comment of several lines, which another syntax can have, becomes as
    /// many comments.
    #[must_use]
    pub fn comment_lines(comment: &Comment) -> String {
        let mut lines = String::new();
        Self::each_line(comment, |line| {
            lines.push_str(line);
            lines.push('\n');
        });
        lines
    }

    /// As [`Self::comment_lines`], where the text stands.
    pub(super) fn push_comment(&mut self, comment: &Comment) {
        Self::each_line(comment, |line| {
            self.text.start_line();
            self.text.push(line);
            self.text.push("\n");
        });
        self.comments += 1;
    }

    fn each_line(comment: &Comment, mut see: impl FnMut(&str)) {
        for line in comment.text().split(BREAKS) {
            see(&["#", line].concat());
        }
    }

    /// Write a comment below everything, in a graph that is open below
    /// everything in it. After the first one no subject can follow there.
    pub fn comment_at_end(&mut self, comment: &Comment) {
        let needs_space = self.is_detached || !self.is_first;
        if needs_space {
            self.text.end_line();
        }
        // The next comment follows this one, unless this is detached.
        self.is_first = true;
        self.is_detached = comment.is_detached();
        self.has_text = true;
        self.push_comment(comment);
    }

    /// How many comments were written so far, each counted once.
    #[must_use]
    pub const fn comments(&self) -> u64 {
        self.comments
    }

    /// Above a subject or a graph.
    pub(super) fn above_subject<'c>(&mut self, comments: impl IntoIterator<Item = &'c Comment>) {
        for comment in comments {
            self.push_comment(comment);
            if comment.is_detached() {
                self.text.end_line();
            }
        }
    }

    /// Start a line for every line of `comment`.
    pub(super) fn above(&mut self, comment: &Comment, indent: usize) {
        Self::each_line(comment, |line| {
            self.text.line(indent);
            self.text.push(line);
        });
        self.comments += 1;
    }

    /// Put `comment` at the end of the line where the text stands, after
    /// what still follows on it.
    pub(super) fn beside(&mut self, comment: &Comment) {
        self.text.end_with(&Self::comment_lines(comment));
        self.comments += 1;
    }
}
