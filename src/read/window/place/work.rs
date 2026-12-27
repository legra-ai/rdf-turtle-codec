//! How much work places are, however many of them are asked for.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    sync::atomic::Ordering,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use tokio::io::{AsyncRead, ReadBuf};

use super::Places;
use crate::{RdfVersion, ReadLimits, Syntax, TurtleReader};

const LONG: usize = 1 << 17;

/// Delivers at most `size` bytes per read.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// A document with one long token, which leaves the window large, and then
/// `small` until it is as long again.
fn document(small: &str) -> String {
    format!(
        "<urn:s> <urn:p> \"{}\" .\n{}",
        "x".repeat(LONG),
        small.repeat(LONG / small.len())
    )
}

fn reader(document: &str, size: usize) -> TurtleReader<Pieces<'_>> {
    let limit = |bytes| NonZeroUsize::new(bytes).unwrap();
    TurtleReader::new(
        Pieces {
            rest: document.as_bytes(),
            size,
        },
        Syntax::Turtle,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: limit(8 << 20),
            prefixes: 4,
        },
    )
}

/// The bytes looked at for places, when the place of every item is `asked`
/// for, and how many items there are.
async fn work(mut reader: TurtleReader<Pieces<'_>>, asked: bool) -> (u64, u64) {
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
        for size in [700, usize::MAX] {
            let (work, items) = work(reader(&document, size), true).await;
            let most = 4 * bytes + items * Places::BLOCK as u64;
            assert!(items > 1_000 && work <= most, "{small:?}: {work} > {most}");
        }
    }
}

/// What is dropped behind a token that stays in the window does not make the
/// token be counted again, however little room there is behind it.
#[tokio::test]
async fn a_long_token_that_waits_is_counted_once() {
    for room in [300, 1_000, 3_000, 40_000] {
        let literal = "x".repeat(LONG - room);
        for between in [
            format!("#{}\n", "c".repeat(LONG)),
            " \n".repeat(LONG / 2),
            "#\n".repeat(LONG / 2),
        ] {
            let document = format!("<urn:s> <urn:p> \"{literal}\" {between}. <urn:s> <urn:p> 1 .");
            let (work, items) = work(reader(&document, 1 << 10), true).await;
            let most = 4 * document.len() as u64 + items * Places::BLOCK as u64;
            assert_eq!(items, 2);
            assert!(work <= most, "{room} {:?}: {work} > {most}", &between[..2]);
        }
    }
}

/// Nor is it counted again when the tokens before it are taken one by one.
#[tokio::test]
async fn a_long_token_moves_with_what_is_counted() {
    let small = "<urn:p> 1 ; ".repeat(20);
    let long = "x".repeat(LONG);
    let document = format!("<urn:s> {small} <urn:p> \"{long}\", 2 ; {small} <urn:p> 3 .\n");
    let document = document.repeat(4);
    for size in [1, 50, 1 << 10] {
        let (work, items) = work(reader(&document, size), false).await;
        let most = 4 * document.len() as u64 + items * Places::BLOCK as u64;
        assert_eq!(items, 4 * 43);
        assert!(work <= most, "{size}: {work} > {most}");
    }
}

#[cfg(feature = "document-writer")]
#[tokio::test]
async fn comments_are_counted_once() {
    for small in ["#\n", "# a\r\n", "<urn:s> <urn:p> 1 . # b\n"] {
        let document = document(small);
        let limit = NonZeroUsize::new(64 << 20).unwrap();
        for size in [700, usize::MAX] {
            let reader = reader(&document, size).with_comments(limit);
            let (work, _) = work(reader, false).await;
            let most = 4 * document.len() as u64;
            assert!(work <= most, "{small:?}: {work} > {most}");
        }
    }
}
