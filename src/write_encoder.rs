//! Serialization of one bounded item into the writer's reused buffer.

use iri_namespace::{NameSyntax, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, GraphName, Literal, LiteralFacets, Subject, Term, Triple};

use crate::{
    RdfVersion, WriteError,
    write_namespace::{Abbreviated, NamespaceCache},
};

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// Appends the text of one item to `output`, refusing to exceed `limit`
/// bytes in total.
pub(super) struct Encoder<'a> {
    pub(super) scope: &'a Iri<String>,
    pub(super) prefixes: &'a PrefixMap,
    pub(super) namespaces: &'a mut NamespaceCache,
    pub(super) syntax: NameSyntax,
    pub(super) version: RdfVersion,
    pub(super) limit: usize,
    pub(super) output: &'a mut String,
}

impl Encoder<'_> {
    pub(super) fn push(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.push_str(text);
        Ok(())
    }

    pub(super) fn iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        // The writer sets no base, so only prefixed or full forms occur.
        let text = iri.as_str();
        let room = self.limit - self.output.len();
        match self.namespaces.abbreviate(self.prefixes, text, self.syntax) {
            Abbreviated::Prefixed(name) => {
                let local = name.local.as_str();
                if name.label.len() + 1 + local.len() > room {
                    return Err(WriteError::Limit { limit: self.limit });
                }
                self.output.push_str(name.label);
                self.output.push(':');
                self.output.push_str(local);
                Ok(())
            }
            Abbreviated::Full => self.absolute_iri(text),
        }
    }

    /// A predicate, using the `a` keyword for `rdf:type`.
    pub(super) fn predicate(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        if iri.as_str() == RDF_TYPE {
            return self.push("a");
        }
        self.iri(iri)
    }

    fn absolute_iri(&mut self, iri: &str) -> Result<(), WriteError> {
        if iri.len() + 2 > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        self.output.push('<');
        self.output.push_str(iri);
        self.output.push('>');
        Ok(())
    }

    pub(super) fn blank(&mut self, blank: &BlankNodeId) -> Result<(), WriteError> {
        if blank.scope() != self.scope {
            return Err(WriteError::ForeignBlankScope);
        }
        let label = blank.label().as_bytes();
        if 3 + 2 * label.len() > self.limit - self.output.len() {
            return Err(WriteError::Limit { limit: self.limit });
        }
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.output.push_str("_:b");
        let mut digits = [0; 64];
        for chunk in label.chunks(digits.len() / 2) {
            for (pair, &byte) in digits.as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                pair[0] = HEX[usize::from(byte >> 4)];
                pair[1] = HEX[usize::from(byte & 15)];
            }
            let digits = &digits[..2 * chunk.len()];
            self.output
                .push_str(std::str::from_utf8(digits).expect("hex digits are ASCII"));
        }
        Ok(())
    }

    pub(super) fn subject(&mut self, subject: &Subject) -> Result<(), WriteError> {
        match subject {
            Subject::Iri(iri) => self.iri(iri),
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
                self.iri(iri)?;
            }
            GraphName::BlankNode(blank) => {
                self.push("GRAPH ")?;
                self.blank(blank)?;
            }
            GraphName::Extension(never) => match *never {},
        }
        self.push(" ")
    }

    pub(super) fn triple(&mut self, triple: &Triple, remaining: usize) -> Result<(), WriteError> {
        self.subject(triple.subject())?;
        self.push(" ")?;
        self.predicate(triple.predicate())?;
        self.push(" ")?;
        self.object(triple.object(), remaining)
    }

    pub(super) fn object(&mut self, object: &Term, remaining: usize) -> Result<(), WriteError> {
        match object {
            Term::Iri(iri) => self.iri(iri),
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
        self.push("\"")?;
        self.escaped(literal.lexical())?;
        self.push("\"")?;
        let metadata = literal.metadata();
        match metadata.facets() {
            LiteralFacets::None => {
                if metadata.datatype().as_str() == XSD_STRING {
                    return Ok(());
                }
                self.push("^^")?;
                self.iri(metadata.datatype())
            }
            LiteralFacets::Language(language) => {
                self.push("@")?;
                self.push(language.as_str())
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                self.require_v12()?;
                self.push("@")?;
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
                .position(|&byte| byte < 0x20 || matches!(byte, b'"' | b'\\' | 0x7f | 0xc2))?;
        // U+0080..U+009F encode as C2 80..C2 9F; other C2 sequences are text.
        if bytes[at] != 0xc2 || matches!(bytes.get(at + 1), Some(0x80..=0x9f)) {
            return Some(at);
        }
        from = at + 2;
    }
}
