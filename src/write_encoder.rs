//! Serialization of one bounded item into the writer's reused buffer.

use iri_namespace::PrefixMap;
use iri_rfc3987::Iri;
use rdf_winnow::is_blank_node_label;

use crate::{
    LiteralStyle, RdfVersion, WriteError,
    text_eq::TextEq,
    view::{
        BlankNodeView, GraphView, IriView, LiteralAnnotation, LiteralView, NestedView, ObjectView,
        SubjectView,
    },
    write_labels::BlankNodeLabels,
    write_namespace::{Abbreviated, IriRole, NameHead, NamespaceCache},
    write_prefixes::PrefixUse,
};

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// Appends the text of one item to `output`, refusing to go beyond `end`.
pub(super) struct Encoder<'a> {
    pub(super) scope: &'a Iri<String>,
    pub(super) prefixes: &'a PrefixMap,
    pub(super) prefix_use: &'a mut PrefixUse,
    pub(super) namespaces: &'a mut NamespaceCache,
    pub(super) version: RdfVersion,
    pub(super) literals: LiteralStyle,
    pub(super) labels: BlankNodeLabels,
    /// The most bytes of an item, to tell the caller.
    pub(super) limit: usize,
    /// The most bytes that `output` may have.
    pub(super) end: usize,
    pub(super) output: &'a mut Vec<u8>,
}

impl Encoder<'_> {
    #[inline(always)]
    fn room(&self) -> usize {
        self.end - self.output.len()
    }

    const fn too_long(&self) -> WriteError {
        WriteError::Limit { limit: self.limit }
    }

    /// Append one ASCII punctuation byte.
    #[inline(always)]
    pub(super) fn push_byte(&mut self, byte: u8) -> Result<(), WriteError> {
        if self.room() == 0 {
            return Err(self.too_long());
        }
        self.output.push(byte);
        Ok(())
    }

    #[inline(always)]
    pub(super) fn push(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.room() {
            return Err(self.too_long());
        }
        self.output.extend_from_slice(text.as_bytes());
        Ok(())
    }

    #[inline(always)]
    pub(super) fn iri(&mut self, iri: IriView<'_>, role: IriRole) -> Result<(), WriteError> {
        // The writer sets no base, so only prefixed or full forms occur.
        let text = iri.as_str();
        if self.prefixes.is_empty() && !self.prefix_use.generates() {
            return self.absolute_iri(text);
        }
        let room = self.room();
        match self
            .namespaces
            .abbreviate(self.prefixes, self.prefix_use, text, role)
        {
            Abbreviated::Prefixed(name) => {
                let local = name.local.as_str();
                let (head, colon) = match name.head {
                    NameHead::Joined(head) => (head, false),
                    NameHead::Label(label) => (label, true),
                };
                if head.len() + usize::from(colon) + local.len() > room {
                    return Err(self.too_long());
                }
                self.output.extend_from_slice(head.as_bytes());
                if colon {
                    self.output.push(b':');
                }
                self.output.extend_from_slice(local.as_bytes());
                Ok(())
            }
            Abbreviated::Full => self.absolute_iri(text),
        }
    }

    /// A predicate, using the `a` keyword for `rdf:type`.
    #[inline(always)]
    pub(super) fn predicate(&mut self, iri: IriView<'_>) -> Result<(), WriteError> {
        if iri.as_str().text_eq(RDF_TYPE) {
            return self.push("a");
        }
        self.iri(iri, IriRole::Predicate)
    }

    fn absolute_iri(&mut self, iri: &str) -> Result<(), WriteError> {
        if iri.len() + 2 > self.room() {
            return Err(self.too_long());
        }
        self.output.push(b'<');
        self.output.extend_from_slice(iri.as_bytes());
        self.output.push(b'>');
        Ok(())
    }

    /// `_:b` + hex(label) for a node of the writer's own scope, and
    /// `_:b` + hex(scope) + `_` + hex(label) for a node of any other scope.
    /// Hex digits never include `_`, so the two forms cannot collide and
    /// distinct scopes or labels always yield distinct written labels.
    #[inline(always)]
    pub(super) fn blank(&mut self, blank: &BlankNodeView<'_>) -> Result<(), WriteError> {
        if self.labels == BlankNodeLabels::Preserved {
            return self.labelled(blank);
        }
        let label = blank.label().as_bytes();
        let scope = blank.scope().as_str();
        let foreign = (!scope.text_eq(self.scope.as_str())).then_some(scope.as_bytes());
        let scoped = foreign.map_or(0, |scope| 2 * scope.len() + 1);
        if 3 + scoped + 2 * label.len() > self.room() {
            return Err(self.too_long());
        }
        self.output.extend_from_slice(b"_:b");
        if let Some(scope) = foreign {
            self.hex(scope);
            self.output.push(b'_');
        }
        self.hex(label);
        Ok(())
    }

    /// `_:` and the caller's label.
    fn labelled(&mut self, blank: &BlankNodeView<'_>) -> Result<(), WriteError> {
        if !blank.scope().as_str().text_eq(self.scope.as_str()) {
            return Err(WriteError::BlankNodeScope);
        }
        if !is_blank_node_label(blank.label()) {
            return Err(WriteError::BlankNodeLabel);
        }
        self.push("_:")?;
        self.push(blank.label())
    }

    /// Appends lowercase hex digits of `bytes`; the caller checked the room.
    #[inline(always)]
    fn hex(&mut self, bytes: &[u8]) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut digits = [0; 64];
        for chunk in bytes.chunks(digits.len() / 2) {
            for (pair, &byte) in digits.as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                *pair = [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]];
            }
            self.output.extend_from_slice(&digits[..2 * chunk.len()]);
        }
    }

    #[inline(always)]
    pub(super) fn subject(&mut self, subject: &SubjectView<'_>) -> Result<(), WriteError> {
        match subject {
            SubjectView::Iri(iri) => self.iri(*iri, IriRole::Subject),
            SubjectView::BlankNode(blank) => self.blank(blank),
        }
    }

    /// `GRAPH name ` for a named graph; nothing for the default graph.
    pub(super) fn graph(&mut self, graph: &GraphView<'_>) -> Result<(), WriteError> {
        match graph {
            GraphView::Default => return Ok(()),
            GraphView::Iri(iri) => {
                self.push("GRAPH ")?;
                self.iri(*iri, IriRole::Graph)?;
            }
            GraphView::BlankNode(blank) => {
                self.push("GRAPH ")?;
                self.blank(blank)?;
            }
        }
        self.push_byte(b' ')
    }

    /// A triple term with at most `remaining` levels. A loop, so that the
    /// nesting takes no stack.
    #[inline(never)]
    fn triple_term(&mut self, term: NestedView<'_>, remaining: usize) -> Result<(), WriteError> {
        self.require_v12()?;
        let mut nested = term;
        let mut levels = 0;
        loop {
            if levels == remaining {
                return Err(WriteError::NestingLimit);
            }
            levels += 1;
            let triple = nested.triple();
            self.push("<<( ")?;
            self.subject(&triple.subject)?;
            self.push_byte(b' ')?;
            self.predicate(triple.predicate)?;
            self.push_byte(b' ')?;
            match triple.object {
                ObjectView::Triple(inner) => nested = inner,
                object => {
                    self.object(&object, 0)?;
                    break;
                }
            }
        }
        for _ in 0..levels {
            self.push(" )>>")?;
        }
        Ok(())
    }

    /// `object`, or the `[` of an anonymous node.
    #[inline(always)]
    pub(super) fn object_or_anonymous(
        &mut self,
        object: Option<&ObjectView<'_>>,
        remaining: usize,
    ) -> Result<(), WriteError> {
        match object {
            Some(object) => self.object(object, remaining),
            None => self.push("[ "),
        }
    }

    #[inline(always)]
    fn object(&mut self, object: &ObjectView<'_>, remaining: usize) -> Result<(), WriteError> {
        match object {
            ObjectView::Iri(iri) => self.iri(*iri, IriRole::Object),
            ObjectView::BlankNode(blank) => self.blank(blank),
            ObjectView::Literal(literal) => self.literal(literal),
            ObjectView::Triple(term) => self.triple_term(*term, remaining),
        }
    }

    #[inline(always)]
    fn literal(&mut self, literal: &LiteralView<'_>) -> Result<(), WriteError> {
        match *literal.annotation() {
            LiteralAnnotation::String => self.quoted(literal.lexical()),
            LiteralAnnotation::WrittenString => {
                self.quoted(literal.lexical())?;
                self.push("^^")?;
                self.iri(IriView::new_unchecked(XSD_STRING), IriRole::Datatype)
            }
            LiteralAnnotation::Datatype(datatype) => self.typed(literal.lexical(), datatype),
            LiteralAnnotation::Language(language) => {
                self.quoted(literal.lexical())?;
                self.push_byte(b'@')?;
                self.push(language.as_str())
            }
            LiteralAnnotation::Directional(language, direction) => {
                self.require_v12()?;
                self.quoted(literal.lexical())?;
                self.push_byte(b'@')?;
                self.push(language.as_str())?;
                self.push("--")?;
                self.push(direction.as_str())
            }
        }
    }

    /// A bare token is safe wherever an object is: the writer puts a space
    /// after every object, so no statement period or name can join it.
    #[inline(always)]
    fn typed(&mut self, lexical: &str, datatype: IriView<'_>) -> Result<(), WriteError> {
        if self.literals.is_bare(lexical, datatype.as_str()) {
            return self.push(lexical);
        }
        self.quoted(lexical)?;
        if datatype.as_str().text_eq(XSD_STRING) {
            return Ok(());
        }
        self.push("^^")?;
        self.iri(datatype, IriRole::Datatype)
    }

    #[inline(always)]
    fn quoted(&mut self, lexical: &str) -> Result<(), WriteError> {
        self.push_byte(b'"')?;
        self.escaped(lexical)?;
        self.push_byte(b'"')
    }

    /// Write a short-string body, copying each run without escapes at once.
    fn escaped(&mut self, mut text: &str) -> Result<(), WriteError> {
        while let Some(at) = first_escape(text) {
            self.push(&text[..at])?;
            let ch = text[at..]
                .chars()
                .next()
                .expect("escape position is a char");
            match ch {
                '"' => self.push("\\\"")?,
                '\\' => self.push("\\\\")?,
                '\n' => self.push("\\n")?,
                '\r' => self.push("\\r")?,
                '\t' => self.push("\\t")?,
                ch => self.push(&format!("\\u{:04X}", u32::from(ch)))?,
            }
            text = &text[at + ch.len_utf8()..];
        }
        self.push(text)
    }

    fn require_v12(&mut self) -> Result<(), WriteError> {
        match self.version {
            RdfVersion::V11 => Err(WriteError::RequiresRdf12),
            RdfVersion::V12 => {
                self.prefix_use.note_rdf12();
                Ok(())
            }
        }
    }
}

/// The byte offset of the first character that a short string must
/// escape: a quote, a backslash or a control character (C0, DEL or C1).
fn first_escape(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut from = 0;
    loop {
        let at = from
            + bytes[from..]
                .iter()
                .position(|&byte| ESCAPE_CANDIDATE[usize::from(byte)])?;
        // U+0080..U+009F encode as C2 80..C2 9F; other C2 sequences are text.
        if bytes[at] != 0xc2 || matches!(bytes.get(at + 1), Some(0x80..=0x9f)) {
            return Some(at);
        }
        from = at + 2;
    }
}

/// Bytes that may start a character a short string escapes.
const ESCAPE_CANDIDATE: [bool; 256] = {
    let mut table = [false; 256];
    let mut byte = 0;
    while byte < 0x20 {
        table[byte] = true;
        byte += 1;
    }
    table[b'"' as usize] = true;
    table[b'\\' as usize] = true;
    table[0x7f] = true;
    table[0xc2] = true;
    table
};
