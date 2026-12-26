//! Every token has the limit, also one that has no end, and what stands
//! between tokens is not held.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{MemoryBudget, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

const LIMIT: usize = 256;
const BUDGET: usize = 64 << 10;

/// Gives `opening`, then `unit` again and again, `most` bytes in all.
struct Endless<'a> {
    opening: &'a [u8],
    unit: &'a [u8],
    /// The bytes given.
    given: usize,
    most: usize,
    /// The bytes of one read.
    size: usize,
    /// The most room a read had.
    room: usize,
}

impl Endless<'_> {
    fn byte(&self, at: usize) -> u8 {
        match at.checked_sub(self.opening.len()) {
            None => self.opening[at],
            Some(at) => self.unit[at % self.unit.len()],
        }
    }
}

impl AsyncRead for &mut Endless<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.room = self.room.max(buffer.remaining());
        let count = self
            .size
            .min(buffer.remaining())
            .min(self.most - self.given);
        for at in self.given..self.given + count {
            buffer.put_slice(&[self.byte(at)]);
        }
        self.given += count;
        Poll::Ready(Ok(()))
    }
}

/// Reads until the first error or the end.
async fn read(source: &mut Endless<'_>, syntax: Syntax) -> Result<(), ReadError> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(LIMIT).unwrap(),
        prefixes: 4,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let mut reader = TurtleReader::new(source, syntax, RdfVersion::V12, scope, limits)
        .with_memory_budget(MemoryBudget::new(BUDGET))
        .unwrap();
    while reader.next_item().await?.is_some() {}
    Ok(())
}

#[tokio::test]
async fn a_token_without_an_end_stops_at_the_limit() {
    for (opening, unit) in [
        // The language tag, its subtags and its direction.
        ("<urn:s> <urn:p> \"a\"@", "a"),
        ("<urn:s> <urn:p> \"a\"@en", "-abcdefg"),
        ("<urn:s> <urn:p> \"a\"@en--", "l"),
        // A directive.
        ("@", "p"),
        ("@prefix", "x"),
        ("@prefix ", "e"),
        ("PREFIX ", "e"),
        ("@prefix e: <urn:", "e"),
        ("@base <urn:", "e"),
        ("BASE <urn:", "e"),
        ("@version \"", "1"),
        ("VERSION \"", "1."),
        ("VERSION '", "1"),
        // Strings.
        ("<urn:s> <urn:p> \"", "a"),
        ("<urn:s> <urn:p> '", "\\u00e9"),
        ("<urn:s> <urn:p> \"", "\\\""),
        ("<urn:s> <urn:p> \"\"\"", "a\"\"\n"),
        ("<urn:s> <urn:p> '''", "é"),
        // IRIs.
        ("<urn:", "a"),
        ("<urn:", "\\U0001F600"),
        ("<urn:", "é"),
        ("<urn:s> <urn:p> \"a\"^^<urn:", "a"),
        // Names, blank node labels and words.
        ("", "a"),
        ("a", "."),
        ("a:", "b"),
        ("a:", "%20"),
        ("a:", "\\-"),
        ("a:", "é"),
        ("a:b", "."),
        ("a:b", ":"),
        ("_:", "a"),
        ("_:a", "."),
        ("_:", "é"),
        ("<urn:s> <urn:p> \"a\"^^e:", "a"),
        // Numbers.
        ("<urn:s> <urn:p> ", "1"),
        ("<urn:s> <urn:p> -", "1"),
        ("<urn:s> <urn:p> +0.", "1"),
        ("<urn:s> <urn:p> .", "1"),
        ("<urn:s> <urn:p> 1e", "1"),
        ("<urn:s> <urn:p> 1.E-", "1"),
    ] {
        for syntax in [Syntax::Turtle, Syntax::TriG] {
            for (size, most) in [(1, 4 << 10), (100, 16 << 10), (usize::MAX, 1 << 20)] {
                let mut source = Endless {
                    opening: opening.as_bytes(),
                    unit: unit.as_bytes(),
                    given: 0,
                    most,
                    size,
                    room: 0,
                };
                let result = read(&mut source, syntax).await;
                assert!(
                    matches!(result, Err(ReadError::TokenLimit { limit: LIMIT })),
                    "{result:?} for {opening}{unit}, reads of {size}"
                );
                // The reader sees it with the next read.
                let allowed = opening.len() + LIMIT + 16 + size.min(BUDGET);
                assert!(
                    source.given <= allowed,
                    "{} bytes of {opening}{unit}, reads of {size}",
                    source.given
                );
            }
        }
    }
}

/// White space and comments have no limit, and take no memory: the window
/// that they go through does not grow.
#[tokio::test]
async fn what_stands_between_tokens_is_not_held() {
    for opening in [
        "",
        "<urn:s>",
        "<urn:s> <urn:p> ",
        "<urn:s> <urn:p> \"a\"",
        "<urn:s> <urn:p> [",
        "<urn:s> <urn:p> (1 ",
        "<urn:s> <urn:p> <<( <urn:a> <urn:b> ",
        "@prefix e: ",
        "VERSION ",
    ] {
        for (start, unit) in [("", " "), ("", "\n"), ("#", "a"), ("#", "é"), ("", "#\n")] {
            for size in [100, usize::MAX] {
                let opening = format!("{opening}{start}");
                let mut source = Endless {
                    opening: opening.as_bytes(),
                    unit: unit.as_bytes(),
                    given: 0,
                    most: 4 * BUDGET + opening.len(),
                    size,
                    room: 0,
                };
                let result = read(&mut source, Syntax::TriG).await;
                assert!(
                    !matches!(result, Err(ReadError::TokenLimit { .. })),
                    "{opening}{unit}: {result:?}"
                );
                assert_eq!(source.given, source.most, "{opening}{unit}");
                assert!(source.room <= BUDGET, "{} for {opening}{unit}", source.room);
            }
        }
    }
}
