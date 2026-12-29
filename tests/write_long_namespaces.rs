//! A namespace that is too long for a made-up prefix.

use std::num::NonZeroUsize;

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{MAX_GENERATED_NAMESPACE_BYTES, RdfVersion, TurtleWriter, WriterLimits};

#[path = "../benches/many_files/allocator.rs"]
mod allocator;

#[global_allocator]
static ALLOCATOR: allocator::Counting = allocator::Counting::new();

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

/// A namespace of `bytes` bytes, a different one for each `number`.
fn namespace(number: usize, bytes: usize) -> String {
    let start = format!("https://e.org/{number}/");
    let fill = bytes - start.len() - 1;
    format!("{start}{}#", "a".repeat(fill))
}

fn quad(namespace: &str) -> Quad {
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Iri(iri(&format!("{namespace}x"))),
    );
    Quad::new(triple, GraphName::Iri(iri("urn:g")))
}

/// Write a document in `TriG` or Turtle, with its declarations at the top or
/// at their first use.
async fn write(
    quads: impl Iterator<Item = Quad>,
    known: &PrefixMap,
    trig: bool,
    top: bool,
) -> String {
    let limits = WriterLimits {
        item_bytes: NonZeroUsize::MAX,
        prefixes: 256,
    };
    let writer = TurtleWriter::with_limits(Vec::new(), iri("urn:scope"), RdfVersion::V11, limits)
        .with_known_prefixes(known)
        .with_generated_prefixes(128);
    let mut writer = if top {
        writer.with_deferred_header()
    } else {
        writer
    };
    for quad in quads {
        if trig {
            writer.write_dataset_item(&DatasetItem::Quad(quad)).await
        } else {
            writer.write_triple(quad.triple()).await
        }
        .unwrap();
    }
    let mut document = Vec::new();
    if top {
        let (body, header) = writer.finish_with_header().await.unwrap();
        header.encode(&mut document);
        document.extend(body);
    } else {
        document = writer.finish().await.unwrap();
    }
    String::from_utf8(document).unwrap()
}

const KINDS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[tokio::test]
async fn only_a_namespace_up_to_the_limit_gets_a_made_up_prefix() {
    let longest = MAX_GENERATED_NAMESPACE_BYTES;
    for (trig, top) in KINDS {
        for (bytes, short_enough) in [(longest - 1, true), (longest, true), (longest + 1, false)] {
            let namespace = namespace(1, bytes);
            let none = PrefixMap::default();
            let text = write(std::iter::once(quad(&namespace)), &none, trig, top).await;
            let case = format!("{bytes} bytes, TriG: {trig}, at the top: {top}");
            assert_eq!(text.contains("PREFIX"), short_enough, "{case}");
            let in_full = text.contains(&format!("<{namespace}x>"));
            assert_eq!(in_full, !short_enough, "{case}");
        }
    }
}

#[tokio::test]
async fn a_long_namespace_that_the_caller_knows_keeps_its_prefix() {
    let namespace = namespace(1, 2 * MAX_GENERATED_NAMESPACE_BYTES);
    let mut known = PrefixMap::default();
    let label = PrefixLabel::try_new("long".to_owned()).unwrap();
    known.declare(label, iri(&namespace)).unwrap();
    for (trig, top) in KINDS {
        let text = write(std::iter::once(quad(&namespace)), &known, trig, top).await;
        assert!(text.contains("long:x"), "TriG: {trig}, at the top: {top}");
    }
}

/// Uses up no prefix either: the short one still gets it.
#[tokio::test]
async fn a_long_namespace_takes_no_place_of_another() {
    let long = (0..200).map(|number| quad(&namespace(number, 3_000)));
    let quads = long.chain(std::iter::once(quad("https://e.org/short#")));
    let text = write(quads, &PrefixMap::default(), false, false).await;
    assert_eq!(text.matches("PREFIX").count(), 1);
    assert!(text.contains("short:x"));
}

/// The bytes that the writer holds at most, for `count` long namespaces.
fn held(count: usize, trig: bool, top: bool) -> usize {
    const BYTES: usize = 64 * 1024;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (peak, _) = ALLOCATOR.observe(|| {
        runtime.block_on(async {
            let limits = WriterLimits {
                item_bytes: NonZeroUsize::MAX,
                prefixes: 256,
            };
            let sink = tokio::io::sink();
            let writer = TurtleWriter::with_limits(sink, iri("urn:scope"), RdfVersion::V11, limits)
                .with_generated_prefixes(128);
            let mut writer = if top {
                writer.with_deferred_header()
            } else {
                writer
            };
            for number in 0..count {
                let quad = quad(&namespace(number, BYTES));
                if trig {
                    writer.write_dataset_item(&DatasetItem::Quad(quad)).await
                } else {
                    writer.write_triple(quad.triple()).await
                }
                .unwrap();
            }
            if top {
                writer.finish_with_header().await.unwrap();
            } else {
                writer.finish().await.unwrap();
            }
        });
    });
    peak
}

/// Other tests of this file run at the same time under `cargo test`, and need
/// far less than the difference that this one allows.
#[test]
fn memory_does_not_grow_with_the_long_namespaces() {
    for (trig, top) in KINDS {
        let few = held(10, trig, top);
        let many = held(120, trig, top);
        assert!(
            many < few + 2 * 1024 * 1024,
            "{few} bytes for 10, {many} for 120, TriG: {trig}, at the top: {top}"
        );
    }
}
