//! Short names can stand for long IRIs, and reading them takes little memory.

use std::{fmt::Write as _, num::NonZeroUsize};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use source::Pieces;
use tokio::io::AsyncRead;

#[path = "long_namespaces/allocator.rs"]
mod allocator;
#[path = "pieces/source.rs"]
mod source;

#[global_allocator]
static ALLOCATOR: allocator::Counting = allocator::Counting::new();

const KIB: usize = 1 << 10;
const MIB: usize = 1 << 20;

/// A reader of tokens up to 1 MiB, of which open structures may hold 32 MiB.
fn reader<R: AsyncRead + Unpin>(document: R) -> TurtleReader<R> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(MIB).unwrap(),
        prefixes: 1 << 14,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    TurtleReader::new(document, Syntax::Turtle, RdfVersion::V12, scope, limits)
}

/// Read to the end or the error, and tell how many items there were.
async fn read<R: AsyncRead + Unpin>(mut reader: TurtleReader<R>) -> Result<usize, ReadError> {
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

/// The most bytes that reading `document` takes, whose lines after the first
/// arrive in pieces of `size` bytes.
fn peak(document: &str, size: usize) -> (usize, Result<usize, ReadError>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (head, body) = document.as_bytes().split_at(document.find('\n').unwrap());
    let pieces = Pieces::new([head].into_iter().chain(body.chunks(size)));
    let mut result = Ok(0);
    let (peak, ..) = ALLOCATOR.observe(|| {
        result = runtime.block_on(read(reader(pieces)));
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
        let (peak, result) = peak(&document, usize::MAX);
        eprintln!(
            "{what}: {} KiB, {} KiB of text, {result:?}",
            peak / KIB,
            document.len() / KIB
        );
        if peak > most {
            failures.push(format!("{what}: {peak} bytes, at most {most}"));
        }
    }
    // A term that is done takes no memory, however many levels are open. In
    // small pieces the name of each is read more than once, so it is shorter.
    let prefix = format!("PREFIX p: <{}>\n", long("urn:", 128 * KIB));
    for size in [usize::MAX, 7, 1] {
        let of = |levels: usize| {
            let document = format!(
                "{prefix}<urn:s> <urn:p> {}1{} .",
                each(levels, &|number| format!("[ <urn:p> p:{number} , ")),
                " ]".repeat(levels)
            );
            let (peak, result) = peak(&document, size);
            assert_eq!(result.unwrap(), 1 + 2 * levels);
            peak
        };
        let (few, many) = (of(25), of(200));
        eprintln!(
            "25 and 200 levels, pieces of {size}: {} and {} KiB",
            few / KIB,
            many / KIB
        );
        if many > few + 2 * MIB {
            failures.push(format!(
                "pieces of {size}: {few} bytes at 25 levels, {many} at 200"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
