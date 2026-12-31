//! The text that a reader holds is bounded in total, not only name by name.
//! Short names can stand for long IRIs, so the length of the document says
//! nothing about it.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{MemoryBudget, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

mod nested;
mod prefixes;

const KIB: usize = 1 << 10;
const MIB: usize = 1 << 20;

/// A reader of tokens up to 1 MiB, of which open structures may hold 32 MiB.
fn reader(document: &str) -> TurtleReader<&[u8]> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(MIB).unwrap(),
        prefixes: 1 << 14,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    TurtleReader::new(
        document.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        scope,
        limits,
    )
}

/// Read to the end or the error, and tell how many items there were.
async fn read(reader: &mut TurtleReader<&[u8]>) -> Result<usize, ReadError> {
    let mut items = 0;
    while reader.lend_item().await?.is_some() {
        items += 1;
    }
    Ok(items)
}

/// An IRI of `bytes` bytes that starts with `start` and ends in a slash.
fn long(start: &str, bytes: usize) -> String {
    format!("{start}{}/", "x".repeat(bytes - start.len() - 1))
}

/// A window of the smallest size makes the reader undo and repeat steps.
fn in_pieces(document: &str) -> TurtleReader<&[u8]> {
    reader(document)
        .with_memory_budget(MemoryBudget::new(512))
        .unwrap()
}
