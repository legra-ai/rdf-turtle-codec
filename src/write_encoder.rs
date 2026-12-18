//! Serialization of one bounded item into the writer's reused buffer.

use iri_namespace::PrefixMap;
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, GraphName, Literal, LiteralFacets, Subject, Term, Triple};

use crate::{
    RdfVersion, WriteError,
    text_eq::TextEq,
    write_namespace::{Abbreviated, IriRole, NameHead, NamespaceCache},
};

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// Appends the text of one item to `output`, refusing to exceed `limit`
/// bytes in total.
pub(super) struct Encoder<'a> {
    pub(super) scope: &'a Iri<String>,
    pub(super) prefixes: &'a PrefixMap,
    pub(super) namespaces: &'a mut NamespaceCache,
    pub(super) version: RdfVersion,
    pub(super) limit: usize,
    pub(super) output: &'a mut Vec<u8>,
}

impl Encoder<'_> {
    /// Append one ASCII punctuation byte.
    #[inline(always)]
    pub(super) fn push_byte(&mut self, byte: u8) -> Result<(), WriteError> {
        if self.output.len() == self.limit {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.push(byte);
        Ok(())
    }

    #[inline(always)]
    pub(super) fn push(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.extend_from_slice(text.as_bytes());
        Ok(())
    }

    #[inline(always)]
    pub(super) fn iri(&mut self, iri: &Iri<String>, role: IriRole) -> Result<(), WriteError> {
        // The writer sets no base, so only prefixed or full forms occur.
        let text = iri.as_str();
        let room = self.limit - self.output.len();
        match self.namespaces.abbreviate(self.prefixes, text, role) {
            Abbreviated::Prefixed(name) => {
                let local = name.local.as_str();
                let (head, colon) = match name.head {
                    NameHead::Joined(head) => (head, false),
                    NameHead::Label(label) => (label, true),
                };
                if head.len() + usize::from(colon) + local.len() > room {
                    return Err(WriteError::Limit { limit: self.limit });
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
    pub(super) fn predicate(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        if iri.as_str().text_eq(RDF_TYPE) {
            return self.push("a");
        }
        self.iri(iri, IriRole::Predicate)
    }

    fn absolute_iri(&mut self, iri: &str) -> Result<(), WriteError> {
        if iri.len() + 2 > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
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
    pub(super) fn blank(&mut self, blank: &BlankNodeId) -> Result<(), WriteError> {
        let label = blank.label().as_bytes();
        let scope = blank.scope().as_str();
        let foreign = (!scope.text_eq(self.scope.as_str())).then_some(scope.as_bytes());
        let scoped = foreign.map_or(0, |scope| 2 * scope.len() + 1);
        if 3 + scoped + 2 * label.len() > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.extend_from_slice(b"_:b");
        if let Some(scope) = foreign {
            self.hex(scope);
            self.output.push(b'_');
        }
        self.hex(label);
        Ok(())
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

    pub(super) fn subject(&mut self, subject: &Subject) -> Result<(), WriteError> {
        match subject {
            Subject::Iri(iri) => self.iri(iri, IriRole::Subject),
            Subject::BlankNode(blank) => self.blank(blank),
            Subject::Extension(never) => match *never {},
        }
    }

    /// `GRAPH name ` for a named graph; nothing for the default graph.
    pub(super) fn graph(&mut self, graph: &GraphName) -> Result<(), WriteError> {
        match graph {
            GraphName::Default => return Ok(()),
            GraphName::Iri(iri) => {
                self.push("GRAPH ")?;
                self.iri(iri, IriRole::Graph)?;
            }
            GraphName::BlankNode(blank) => {
                self.push("GRAPH ")?;
                self.blank(blank)?;
            }
            GraphName::Extension(never) => match *never {},
        }
        self.push_byte(b' ')
    }

    pub(super) fn triple(&mut self, triple: &Triple, remaining: usize) -> Result<(), WriteError> {
        self.subject(triple.subject())?;
        self.push_byte(b' ')?;
        self.predicate(triple.predicate())?;
        self.push_byte(b' ')?;
        self.object(triple.object(), remaining)
    }

    pub(super) fn object(&mut self, object: &Term, remaining: usize) -> Result<(), WriteError> {
        match object {
            Term::Iri(iri) => self.iri(iri, IriRole::Object),
            Term::BlankNode(blank) => self.blank(blank),
            Term::Literal(literal) => self.literal(literal),
            Term::Triple(inner) => {
                self.require_v12()?;
                let remaining = remaining.checked_sub(1).ok_or(WriteError::NestingLimit)?;
                self.push("<<( ")?;
                self.triple(inner, remaining)?;
                self.push(" )>>")
            }
            Term::Extension(never) => match *never {},
        }
    }

    fn literal(&mut self, literal: &Literal) -> Result<(), WriteError> {
        self.push_byte(b'"')?;
        self.escaped(literal.lexical())?;
        self.push_byte(b'"')?;
        let metadata = literal.metadata();
        match metadata.facets() {
            LiteralFacets::None => {
                if metadata.datatype().as_str().text_eq(XSD_STRING) {
                    return Ok(());
                }
                self.push("^^")?;
                self.iri(metadata.datatype(), IriRole::Datatype)
            }
            LiteralFacets::Language(language) => {
                self.push_byte(b'@')?;
                self.push(language.as_str())
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                self.require_v12()?;
                self.push_byte(b'@')?;
                self.push(language.as_str())?;
                self.push("--")?;
                self.push(direction.as_str())
            }
        }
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

    fn require_v12(&self) -> Result<(), WriteError> {
        match self.version {
            RdfVersion::V11 => Err(WriteError::RequiresRdf12),
            RdfVersion::V12 => Ok(()),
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
