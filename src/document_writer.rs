//! Whole documents in canonical form 1.

use iri_namespace::{AbbreviationPolicy, NameSyntax, PrefixMap, PrefixSyntax};
use iri_rfc3987::Iri;
use rdf_canonical_form::{NodeId, Property, SubjectTree, Value};

use crate::RdfVersion;

mod error;
mod features;
mod layout;
mod names;
mod string;
mod term;
mod text;

use layout::Layout;
use term::TermWriter;
use text::Text;
pub use {error::DocumentError, names::NameRole};

/// Writes a graph as one Turtle document in canonical form 1.
///
/// Call [`Self::subject`] for each subject of an
/// [`OrderedGraph`](rdf_canonical_form::OrderedGraph) in its order. The writer
/// does no I/O. It appends to a buffer, which [`Self::take`] hands over. Take
/// it after every subject, or whenever [`Self::is_full`], and wait for your
/// sink before going on; then the buffer holds little more than one subject.
///
/// The document starts with [`Self::header`], which is known last: it declares
/// only the prefixes that the text uses. So keep the subjects somewhere, in a
/// temporary file if there are many, until the header is written. An IRI is
/// abbreviated only where iri-namespace splits it, and stays absolute
/// otherwise.
///
/// After an error the document cannot be completed.
#[derive(Debug)]
pub struct DocumentWriter<'a> {
    terms: TermWriter<'a>,
    text: Text,
    is_first: bool,
}

/// Something that is left to write.
#[derive(Debug, Clone, Copy)]
enum Task<'t> {
    Property {
        property: &'t Property,
        indent: usize,
    },
    Value(&'t Value),
    Text(&'static str),
    /// A new line with this indentation.
    Line(usize),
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
        let top = tree.top();
        let subject = self.terms.subject(tree);
        self.text.push(&subject);
        let properties = tree.properties(top);
        let starts_with_type = Self::starts_with_type(properties);
        for (at, property) in properties.iter().enumerate() {
            if at == 0 && starts_with_type {
                self.text.push(" ");
            } else {
                self.text.line(Layout::INDENT);
            }
            let indent = Layout::INDENT;
            self.write(tree, Task::Property { property, indent })?;
            self.text.push(Layout::NEXT_PROPERTY);
        }
        self.end_subject();
        Ok(())
    }

    /// What comes before the first subject: the version if the document needs
    /// it, the `base` if you pass one, and the prefixes of all names that were
    /// written so far. The IRIs of the document stay absolute with a base.
    #[must_use]
    pub fn header(&self, base: Option<&Iri<String>>) -> String {
        let mut header = String::new();
        let mut directive = |line: &str| {
            header.push_str(line);
            header.push('\n');
        };
        if self.terms.version() == RdfVersion::V12 {
            directive("VERSION \"1.2\"");
        }
        if let Some(base) = base {
            directive(&format!("BASE <{base}>"));
        }
        for binding in self.terms.used() {
            let label = binding.label().as_str();
            let namespace = binding.namespace().as_str();
            directive(&PrefixSyntax::Sparql.format_declaration(label, namespace));
        }
        if !header.is_empty() && !self.is_first {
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
                Task::Property { property, indent } => {
                    self.property(tree, property, indent, &mut open)?;
                }
                Task::Value(value) => self.value(tree, value, &mut open)?,
                Task::Text(text) => self.text.push(text),
                Task::Line(indent) => self.text.line(indent),
            }
            // They were added in the order of the text, and the last is next.
            open[start..].reverse();
        }
        Ok(())
    }

    /// Write a property where the text stands. `indent` is that of the
    /// properties of its node.
    fn property<'t>(
        &mut self,
        tree: &'t SubjectTree,
        property: &'t Property,
        indent: usize,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        let verb = self.terms.verb(property.predicate());
        self.text.push(&verb);
        let values = property.values();
        let room = Layout::room(self.text.column() + 1);
        if let Some(line) = self.flat_values(tree, values, room)? {
            self.text.push(" ");
            self.text.push(&line);
        } else if let [value] = values {
            open.extend([Task::Text(" "), Task::Value(value)]);
        } else {
            for (at, value) in values.iter().enumerate() {
                if at > 0 {
                    open.push(Task::Text(Layout::NEXT_VALUE));
                }
                open.extend([Task::Line(indent + Layout::INDENT), Task::Value(value)]);
            }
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
            self.text.push("(");
            for member in members {
                open.extend([Task::Line(indent), Task::Value(member)]);
            }
            open.extend([Task::Line(outer), Task::Text(")")]);
            return Ok(());
        }
        self.text.push("[");
        let properties = tree.properties(*node);
        let starts_with_type = Self::starts_with_type(properties);
        for (at, property) in properties.iter().enumerate() {
            if at > 0 {
                open.push(Task::Text(Layout::NEXT_PROPERTY));
            }
            open.push(if at == 0 && starts_with_type {
                Task::Text(" ")
            } else {
                Task::Line(indent)
            });
            open.push(Task::Property { property, indent });
        }
        open.extend([Task::Line(outer), Task::Text("]")]);
        Ok(())
    }

    /// The values on one line, if they fit in `room` columns.
    fn flat_values(
        &mut self,
        tree: &SubjectTree,
        values: &[Value],
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        let mut line = String::new();
        let mut left = room;
        for (at, value) in values.iter().enumerate() {
            if at > 0 {
                let separator = [Layout::NEXT_VALUE, " "].concat();
                let Some(rest) = left.checked_sub(separator.len()) else {
                    return Ok(None);
                };
                line.push_str(&separator);
                left = rest;
            }
            let Some(flat) = self.flat_value(tree, value, left)? else {
                return Ok(None);
            };
            left -= Text::columns(&flat);
            line.push_str(&flat);
        }
        Ok(Some(line))
    }

    /// A value on one line, if it fits in `room` columns. A blank node with
    /// several properties never does. This calls itself for nested nodes, but
    /// each of them takes columns, so not often.
    fn flat_value(
        &mut self,
        tree: &SubjectTree,
        value: &Value,
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        let flat = match value {
            Value::Node(node) => match self.flat_node(tree, *node, room)? {
                Some(flat) => flat,
                None => return Ok(None),
            },
            _ => self.terms.value(value)?,
        };
        let fits = !flat.contains('\n') && Text::columns(&flat) <= room;
        Ok(fits.then_some(flat))
    }

    fn flat_node(
        &mut self,
        tree: &SubjectTree,
        node: NodeId,
        room: usize,
    ) -> Result<Option<String>, DocumentError> {
        if let Some(Ok(members)) = tree.collection(node) {
            let mut line = String::from("(");
            let Some(mut left) = room.checked_sub("( )".len()) else {
                return Ok(None);
            };
            for member in members {
                let Some(rest) = left.checked_sub(" ".len()) else {
                    return Ok(None);
                };
                let Some(flat) = self.flat_value(tree, member, rest)? else {
                    return Ok(None);
                };
                left = rest - Text::columns(&flat);
                line.push(' ');
                line.push_str(&flat);
            }
            line.push_str(" )");
            return Ok(Some(line));
        }
        match tree.properties(node) {
            [] => Ok(Some("[]".to_owned())),
            [property] => {
                let verb = self.terms.verb(property.predicate());
                let Some(left) = room.checked_sub(Text::columns(&verb) + "[   ]".len()) else {
                    return Ok(None);
                };
                let values = self.flat_values(tree, property.values(), left)?;
                Ok(values.map(|values| format!("[ {verb} {values} ]")))
            }
            _ => Ok(None),
        }
    }
}

/// How an IRI becomes a name.
const NAMES: (NameSyntax, AbbreviationPolicy) =
    (NameSyntax::Turtle, AbbreviationPolicy::SplitAtSeparator);
