//! Short names can stand for long IRIs, and reading them takes little memory.

use std::{fmt::Write as _, num::NonZeroUsize};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

#[path = "long_namespaces/allocator.rs"]
mod allocator;

#[global_allocator]
static ALLOCATOR: allocator::Counting = allocator::Counting::new();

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

/// The most bytes that reading `document` takes.
fn peak(document: &str) -> (usize, Result<usize, ReadError>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut result = Ok(0);
    let (peak, ..) = ALLOCATOR.observe(|| {
        result = runtime.block_on(read(&mut reader(document)));
    });
    (peak, result)
}

/// The only test of this file, because others that run at the same time would
/// count.
#[test]
fn short_names_never_take_much_memory() {
    let prefix = format!("PREFIX p: <{}>\n", long("urn:", MIB - 8));
    let mut failures = Vec::new();
    let each = |count: usize, part: &dyn Fn(usize) -> String| {
        (0..count).fold(String::new(), |mut text, number| {
            write!(text, "{}", part(number)).unwrap();
            text
        })
    };
    for (what, document, most) in [
        (
            "namespaces relative to a long base",
            format!(
                "BASE <{}>\n{}",
                long("http://e.org/", 64 * KIB),
                each(4000, &|number| format!("PREFIX a{number}: <{number}/>\n"))
            ),
            16 * MIB,
        ),
        (
            "predicates of the outermost levels",
            format!(
                "{prefix}<urn:s> <urn:p> {}",
                each(63, &|number| format!("[ p:{number} "))
            ),
            48 * MIB,
        ),
        (
            "nested triple terms",
            format!(
                "{prefix}<urn:s> <urn:p> {}",
                each(32, &|number| format!("<<( p:s{number} p:p{number} "))
            ),
            48 * MIB,
        ),
        (
            "objects that are done, in levels that are open",
            format!(
                "{prefix}<urn:s> <urn:p> {}1{} .",
                each(200, &|number| format!("[ <urn:p> p:{number} , ")),
                " ]".repeat(200)
            ),
            16 * MIB,
        ),
        (
            "names that leave most of the base out",
            format!(
                "BASE <{}>\n<urn:s> <urn:p> {}",
                long("http://e.org/", MIB - 8),
                each(200, &|number| format!("[ <../p{number}> "))
            ),
            16 * MIB,
        ),
        (
            "names that are read again",
            format!(
                "{prefix}{}",
                each(200, &|number| format!(
                    "<urn:s> <urn:p> p:{number} , p:{number} , p:{number} .\n"
                ))
            ),
            16 * MIB,
        ),
    ] {
        let (peak, result) = peak(&document);
        eprintln!(
            "{what}: {} KiB, {} KiB of text, {result:?}",
            peak / KIB,
            document.len() / KIB
        );
        if peak > most {
            failures.push(format!("{what}: {peak} bytes, at most {most}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
