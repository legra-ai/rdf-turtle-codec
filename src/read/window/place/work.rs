//! How much work places are, however many of them are asked for.

use std::{num::NonZeroUsize, sync::atomic::Ordering};

use iri_rfc3987::Iri;

use super::Places;
use crate::{RdfVersion, ReadLimits, Syntax, TurtleReader};

/// A document with one long token, which leaves the window large, and then
/// `small` until it is as long again.
fn document(small: &str) -> String {
    const LONG: usize = 1 << 17;
    format!(
        "<urn:s> <urn:p> \"{}\" .\n{}",
        "x".repeat(LONG),
        small.repeat(LONG / small.len())
    )
}

fn reader(document: &str) -> TurtleReader<&[u8]> {
    let size = |bytes| NonZeroUsize::new(bytes).unwrap();
    TurtleReader::new(
        document.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: size(8 << 20),
            prefixes: 4,
        },
    )
}

/// The bytes looked at for places, when the place of every item is `asked`
/// for, and how many items there are.
async fn work(mut reader: TurtleReader<&[u8]>, asked: bool) -> (u64, u64) {
    let mut items = 0;
    while reader.next_item().await.unwrap().is_some() {
        if asked {
            assert!(reader.position().byte_offset() > 0);
        }
        items += 1;
    }
    (reader.window.places.work.load(Ordering::Relaxed), items)
}

#[tokio::test]
async fn the_places_of_items_cost_a_block_each() {
    for small in [
        "<urn:s> <urn:p> 1 .\n",
        "<s:> <p:> 1,2 .",
        "[] <p:> () .\n#\n",
    ] {
        let document = document(small);
        let bytes = document.len() as u64;
        let (work, items) = work(reader(&document), true).await;
        let most = 4 * bytes + items * Places::BLOCK as u64;
        assert!(items > 1_000 && work <= most, "{small:?}: {work} > {most}");
    }
}

#[cfg(feature = "document-writer")]
#[tokio::test]
async fn comments_are_counted_once() {
    for small in ["#\n", "# a\r\n", "<urn:s> <urn:p> 1 . # b\n"] {
        let document = document(small);
        let limit = NonZeroUsize::new(64 << 20).unwrap();
        let reader = reader(&document).with_comments(limit);
        let (work, _) = work(reader, false).await;
        let most = 4 * document.len() as u64;
        assert!(work <= most, "{small:?}: {work} > {most}");
    }
}
