//! Whole documents in canonical form 1.

use iri_namespace::{AbbreviationPolicy, NameSyntax, PrefixMap, PrefixSyntax};
use iri_rfc3987::Iri;
use rdf_canonical_form::{Comment, NodeId, Property, PropertyComments, SubjectTree, Value};

use crate::RdfVersion;

mod comments;
mod error;
mod features;
mod flat;
mod full_iri;
mod graphs;
mod layout;
mod names;
mod string;
mod term;
mod text;

use comments::{Commented, Notes};
use full_iri::FullIri;
use layout::Layout;
use term::TermWriter;
use text::Text;
pub use {
    comments::{PrefixComments, StartComments},
    error::DocumentError,
    names::NameRole,
};

/// Writes a graph as one Turtle document in canonical form 1, or a dataset as
/// one TriG document.
///
/// Call [`Self::subject`] for each subject of an
/// [`OrderedGraph`](rdf_canonical_form::OrderedGraph) in its order. The writer
/// does no I/O. It appends to a buffer, which [`Self::take`] hands over. Take
/// it after every subject, or whenever [`Self::is_full`], and wait for your
/// sink before going on; then the buffer holds little more than one subject.
///
/// For a dataset, write the default graph first, and then each named graph
/// between [`Self::begin_graph`] and [`Self::end_graph`]. The result is Turtle
/// if there is none.
///
/// The document starts with [`Self::header`], which is known last: it declares
/// only the prefixes that the text uses. So keep the subjects somewhere, in a
/// temporary file if there are many, until the header is written. An IRI is
/// abbreviated only where iri-namespace splits it, and stays absolute
/// otherwise.
///
/// Characters that nobody sees, or that change how the text around them is
/// shown, are written as codes, such as `\u200B`:
/// [`InvisibleCharacters`](rdf_canonical_form::InvisibleCharacters) lists
/// them. That is so in strings and in IRIs, and an IRI with one of them has no
/// prefixed name. Tab, line feed and carriage return in strings have their
/// usual forms. A comment has no codes, so its text stays as it is.
///
/// The comments of the graph go with what they belong to, on lines of their own
/// above it or at the end of its line. They do not count for the length of a
/// line, but a value with a comment is not on one line with others. For the
/// comments of the document itself there are [`StartComments`],
/// [`Self::header_with_comments`] and [`Self::comment_at_end`].
///
/// After an error the document cannot be completed.
#[derive(Debug)]
pub struct DocumentWriter<'a> {
    terms: TermWriter<'a>,
    text: Text,
    is_first: bool,
    /// There is text, so the header needs an empty line after it.
    has_text: bool,
    /// The last comment at the end has an empty line after it.
    is_detached: bool,
    comments: u64,
}

/// Something that is left to write.
#[derive(Debug, Clone, Copy)]
enum Task<'t> {
    Property(PropertyTask<'t>),
    Value(&'t Value),
    Text(&'static str),
    /// A new line with this indentation.
    Line(usize),
    /// A comment on lines of its own with this indentation.
    Above(&'t Comment, usize),
    /// A comment at the end of this line.
    Beside(&'t Comment),
}

/// A property that is left to write.
#[derive(Debug, Clone, Copy)]
struct PropertyTask<'t> {
    property: &'t Property,
    comments: Option<&'t PropertyComments>,
    indent: usize,
    /// It goes on the line where the text stands, if no comment is above it.
    is_inline: bool,
}

impl<'a> DocumentWriter<'a> {
    /// When to hand the buffer over.
    const FULL: usize = 64 * 1024;

    /// A writer for a document that may use `prefixes` and
    /// has the features of `version`. [`RdfVersion::of_triple`] tells which
    /// version a statement needs.
    #[must_use]
    pub const fn new(prefixes: &'a PrefixMap, version: RdfVersion) -> Self {
        Self {
            terms: TermWriter::new(prefixes, version),
            text: Text::new(),
            is_first: true,
            has_text: false,
            is_detached: false,
            comments: 0,
        }
    }

    /// Write a top-level subject with everything nested in it.
    ///
    /// # Errors
    ///
    /// [`DocumentError::RequiresRdf12`].
    pub fn subject(&mut self, tree: &SubjectTree) -> Result<(), DocumentError> {
        if !std::mem::take(&mut self.is_first) {
            self.text.end_line();
        }
        self.has_text = true;
        let top = tree.top();
        let comments = tree.comments(top);
        self.above_subject(comments.map_or(&[][..], |it| it.above()));
        let subject = self.terms.subject(tree);
        self.text.start_line();
        self.text.push(&subject);
        let properties = tree.properties(top);
        let starts_with_type = Self::starts_with_type(properties);
        for (at, property) in properties.iter().enumerate() {
            let property = Task::Property(PropertyTask {
                property,
                comments: comments.and_then(|it| it.property(at)),
                indent: Layout::INDENT,
                is_inline: at == 0 && starts_with_type,
            });
            self.write(tree, property)?;
            self.text.push(Layout::NEXT_PROPERTY);
        }
        for comment in comments.map_or(&[][..], |it| it.end()) {
            self.above(comment, Layout::INDENT);
        }
        self.end_subject();
        Ok(())
    }

    /// What comes before the first subject: the version if the document needs
    /// it, the `base` if you pass one, and the prefixes of all names that were
    /// written so far. The IRIs of the document stay absolute with a base.
    #[must_use]
    pub fn header(&mut self, base: Option<&Iri<String>>) -> String {
        self.header_with_comments(base, &PrefixComments::new())
    }

    /// As [`Self::header`], with the comments of the prefixes that it
    /// declares. [`PrefixComments::take_unused`] has the others.
    #[must_use]
    pub fn header_with_comments(
        &mut self,
        base: Option<&Iri<String>>,
        comments: &PrefixComments,
    ) -> String {
        let mut written = 0;
        let mut header = String::new();
        let mut directive = |line: &str| {
            header.push_str(line);
            header.push('\n');
        };
        if self.terms.version() == RdfVersion::V12 {
            directive("VERSION \"1.2\"");
        }
        if let Some(base) = base {
            directive(&format!("BASE {}", FullIri::new(base.as_str()).text()));
        }
        for binding in self.terms.used() {
            let label = binding.label().as_str();
            let namespace = binding.namespace().as_str();
            let notes = comments.notes(namespace);
            for comment in &notes.above {
                directive(Self::comment_lines(comment).trim_end_matches('\n'));
            }
            let declaration = PrefixSyntax::Sparql.format_declaration(label, namespace);
            match notes.beside {
                Some(comment) => directive(&format!("{declaration} #{}", comment.text())),
                None => directive(&declaration),
            }
            written += notes.above.len() as u64 + u64::from(notes.beside.is_some());
        }
        self.comments += written;
        if !header.is_empty() && self.has_text {
            header.push('\n');
        }
        header
    }

    /// Whether the buffer has 64 KiB or more.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.text.len() >= Self::FULL
    }

    /// Take what was written since the last call.
    #[must_use]
    pub fn take(&mut self) -> String {
        self.text.take()
    }

    /// Whether the first property may follow the subject or the `[` on its
    /// line. Only `a` may; every other property has a line of its own.
    fn starts_with_type(properties: &[Property]) -> bool {
        properties
            .first()
            .is_some_and(|property| property.predicate().as_str() == TermWriter::RDF_TYPE)
    }

    /// The full stop after a subject has a line of its own, so that adding a
    /// property changes no other line. This is the only place that knows.
    fn end_subject(&mut self) {
        self.text.line(0);
        self.text.push(".");
        self.text.end_line();
    }

    /// Do `task` and all that follows from it. Nodes nest as deep as the
    /// input has them, so what is left to do is on the heap.
    fn write<'t>(&mut self, tree: &'t SubjectTree, task: Task<'t>) -> Result<(), DocumentError> {
        // bounded: a few per property and value of the subject.
        let mut open = vec![task];
        while let Some(task) = open.pop() {
            let start = open.len();
            match task {
                Task::Property(property) => self.property(tree, property, &mut open)?,
                Task::Value(value) => self.value(tree, value, &mut open)?,
                Task::Text(text) => self.text.push(text),
                Task::Line(indent) => self.text.line(indent),
                Task::Above(comment, indent) => self.above(comment, indent),
                Task::Beside(comment) => self.beside(comment),
            }
            // They were added in the order of the text, and the last is next.
            open[start..].reverse();
        }
        Ok(())
    }

    /// Write a property with its comments.
    fn property<'t>(
        &mut self,
        tree: &'t SubjectTree,
        task: PropertyTask<'t>,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        let PropertyTask {
            property,
            comments,
            indent,
            is_inline,
        } = task;
        let verb = self.terms.verb(property.predicate());
        let values = property.values();
        let notes = comments.map_or_else(
            || Notes::new(&[], &[]),
            |it| Notes::new(it.above(), it.line()),
        );
        let is_inline = is_inline && notes.above.is_empty();
        let start = if is_inline {
            self.text.column() + " ".len()
        } else {
            self.text.base() + indent
        };
        let room = Layout::room(start + Text::columns(&verb) + " ".len());
        let line = match comments {
            Some(comments) if comments.has_values() => None,
            _ => self.flat_values(tree, values, room)?,
        };
        // A comment on all values ends the line that has them all.
        let (beside, above) = match line {
            Some(_) => (notes.beside, None),
            None => (None, notes.beside),
        };
        if is_inline && above.is_none() {
            self.text.push(" ");
        } else {
            for comment in notes.above.into_iter().chain(above) {
                self.above(comment, indent);
            }
            self.text.line(indent);
        }
        self.text.push(&verb);
        if let Some(line) = line {
            self.text.push(" ");
            self.text.push(&line);
            open.extend(beside.map(Task::Beside));
            return Ok(());
        }
        let mut separator = None;
        for (at, value) in values.iter().enumerate() {
            let notes = Notes::of_value(tree, comments, at, value);
            open.extend(separator.replace(Task::Text(Layout::NEXT_VALUE)));
            if values.len() == 1 && notes.above.is_empty() {
                open.push(Task::Text(" "));
            } else {
                let indent = indent + Layout::INDENT;
                open.extend(notes.above.into_iter().map(|it| Task::Above(it, indent)));
                open.push(Task::Line(indent));
            }
            open.push(Task::Value(value));
            open.extend(notes.beside.map(Task::Beside));
        }
        Ok(())
    }

    /// Write one value where the text stands, over several lines if it does
    /// not fit in this one.
    fn value<'t>(
        &mut self,
        tree: &'t SubjectTree,
        value: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        let room = Layout::room(self.text.column());
        if let Some(flat) = self.flat_value(tree, value, room)? {
            self.text.push(&flat);
            return Ok(());
        }
        let Value::Node(node) = value else {
            let term = self.terms.value(value)?;
            self.text.push(&term);
            return Ok(());
        };
        let outer = self.text.indent();
        let indent = outer + Layout::INDENT;
        if let Some(Ok(members)) = tree.collection(*node) {
            self.members(tree, *node, &members, open);
            return Ok(());
        }
        self.text.push("[");
        let comments = tree.comments(*node);
        let properties = tree.properties(*node);
        let starts_with_type = Self::starts_with_type(properties);
        for (at, property) in properties.iter().enumerate() {
            if at > 0 {
                open.push(Task::Text(Layout::NEXT_PROPERTY));
            }
            open.push(Task::Property(PropertyTask {
                property,
                comments: comments.and_then(|it| it.property(at)),
                indent,
                is_inline: at == 0 && starts_with_type,
            }));
        }
        let end = comments.map_or(&[][..], |it| it.end());
        open.extend(end.iter().map(|it| Task::Above(it, indent)));
        open.extend([Task::Line(outer), Task::Text("]")]);
        Ok(())
    }

    /// Write a collection with one member on each line.
    fn members<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
        members: &[&'t Value],
        open: &mut Vec<Task<'t>>,
    ) {
        let outer = self.text.indent();
        let indent = outer + Layout::INDENT;
        let comments = tree.collection_comments(node);
        let comments = comments.as_ref();
        self.text.push("(");
        for (at, member) in members.iter().enumerate() {
            let own = comments.and_then(|it| it.member(at));
            let above = own.map_or(&[][..], |it| it.above());
            let line = own.map_or(&[][..], |it| it.line());
            let notes = Notes::new(
                above.iter().copied().chain(tree.above(member)),
                line.iter().copied(),
            );
            open.extend(notes.above.into_iter().map(|it| Task::Above(it, indent)));
            open.extend([Task::Line(indent), Task::Value(member)]);
            open.extend(notes.beside.map(Task::Beside));
        }
        let end = comments.map_or(&[][..], |it| it.end());
        open.extend(end.iter().map(|&it| Task::Above(it, indent)));
        open.extend([Task::Line(outer), Task::Text(")")]);
    }
}

/// How an IRI becomes a name.
const NAMES: (NameSyntax, AbbreviationPolicy) =
    (NameSyntax::Turtle, AbbreviationPolicy::SplitAtSeparator);
