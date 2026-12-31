//! What a piece of a document costs does not depend on what was read before.

use std::{fmt::Write as _, num::NonZeroUsize};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader};

#[path = "long_namespaces/allocator.rs"]
mod allocator;
#[path = "pieces/source.rs"]
mod source;

use source::Pieces;

#[global_allocator]
static ALLOCATOR: allocator::Counting = allocator::Counting::new();

/// The bytes of all allocations for reading `head` at once and then `body` in pieces of
/// `size` bytes, and the items.
fn allocated(head: &str, body: &str, size: usize) -> (usize, usize) {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(1 << 20).unwrap(),
        prefixes: 1 << 14,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let pieces = std::iter::once(head.as_bytes()).chain(body.as_bytes().chunks(size));
    let source = Pieces::new(pieces);
    let mut reader = TurtleReader::new(source, Syntax::TriG, RdfVersion::V12, scope, limits);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut items = 0;
    let (_, _, bytes) = ALLOCATOR.observe(|| {
        runtime.block_on(async {
            while reader.lend_item().await.unwrap().is_some() {
                items += 1;
            }
        });
    });
    (bytes, items)
}

/// The only test of this file, because others that run at the same time would
/// count.
///
/// A step that has to wait for a token runs again when that arrives, so a long
/// subject may be read twice. More pieces after it must not cost more for that
/// subject or for the prefixes: a body of twice the length adds what its second
/// half needs, and one copy of either is 300,000 bytes or more.
#[test]
fn small_pieces_copy_nothing() {
    let mut prefixes = "PREFIX a: <urn:a#>\n".to_owned();
    for label in 0..5_000 {
        writeln!(prefixes, "PREFIX p{label}: <http://e.org/{label}/>").unwrap();
    }
    let long = format!("PREFIX a: <urn:a#>\n<urn:{}>\n", "x".repeat(500_000));
    let collection = format!("{long} a:p (");
    for (name, head, repeated, end) in [
        (
            "prefixes",
            &prefixes,
            "<urn:a> a:p <urn:b> , \"text\" ; a:q _:b .\n",
            "",
        ),
        ("a long subject", &long, "a:p <urn:b> ;\n", "."),
        ("space after a long subject", &long, "          ", "a:p 1 ."),
        ("a comment", &prefixes, "# comment ", ""),
        ("a collection", &collection, " a:b", ")."),
    ] {
        let body = |count: usize| format!("{}{end}", repeated.repeat(count));
        for size in [1, 2, 7] {
            let (once, items) = allocated(head, &body(500), size);
            let (twice, more) = allocated(head, &body(1_000), size);
            let most = 512 * (more - items) + 20_000;
            assert!(
                twice.saturating_sub(once) <= most,
                "{name}, pieces of {size}: {once} bytes, and {twice} for twice the length; \
                 at most {most} more"
            );
        }
    }
}
