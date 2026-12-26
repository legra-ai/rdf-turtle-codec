//! A byte order mark at the start of a document is not a part of it.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{DocumentPosition, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

const MARK: &str = "\u{FEFF}";

/// Delivers at most `size` bytes per read, and is not ready before each one.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    waited: bool,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.waited = !self.waited;
        if self.waited {
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

type Read = (Vec<DatasetItem>, Option<(ReadError, DocumentPosition)>);

async fn read(document: &[u8], syntax: Syntax, size: usize) -> Read {
    let mut reader = TurtleReader::new(
        Pieces {
            rest: document,
            size,
            waited: false,
        },
        syntax,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(1 << 12).unwrap(),
            prefixes: 4,
        },
    );
    let mut items = Vec::new();
    loop {
        match reader.next_item().await {
            Ok(Some(item)) => items.push(item),
            Ok(None) => return (items, None),
            Err(error) => {
                let position = reader.error_position().expect("a position");
                return (items, Some((error, position)));
            }
        }
    }
}

const SIZES: [usize; 5] = [1, 2, 3, 4, usize::MAX];

#[tokio::test]
async fn a_mark_at_the_start_is_skipped() {
    for syntax in [Syntax::Turtle, Syntax::TriG] {
        for document in [
            "",
            "\n",
            "# only a comment",
            "<urn:s> <urn:p> 1 .",
            "PREFIX e: <urn:e:>\ne:s e:p e:o .",
            "@prefix : <urn:e:> . :s :p :o .",
            "\r\n# a comment\r\n_:b <urn:p> 'x' .\r\n",
        ] {
            let (expected, error) = read(document.as_bytes(), syntax, usize::MAX).await;
            assert!(error.is_none(), "{error:?} in {document:?}");
            for size in SIZES {
                let marked = format!("{MARK}{document}");
                let (items, error) = read(marked.as_bytes(), syntax, size).await;
                assert!(error.is_none(), "{error:?} in {marked:?}");
                assert_eq!(items, expected, "reads of {size}: {marked:?}");
            }
        }
    }
}

/// Checks that reading fails where `§` stands, which is left out.
async fn fails_at_mark(marked: &str) {
    let (before, after) = marked.split_once('§').expect("a mark");
    let expected = DocumentPosition::START.after(before.as_bytes());
    let document = format!("{before}{after}");
    for size in SIZES {
        let (_, error) = read(document.as_bytes(), Syntax::Turtle, size).await;
        let (error, position) = error.expect("an error");
        assert_eq!(position, expected, "{error}, reads of {size}: {marked:?}");
    }
}

#[tokio::test]
async fn it_counts_in_the_position_of_an_error() {
    let long = "<urn:s> <urn:p> 'é' .\n".repeat(400);
    for document in [
        "§] .",
        "<urn:s> <urn:p> §.",
        "<urn:s> <urn:p> 1 .\n<urn:s> §] .",
        "<urn:s> <urn:p> 1\n§",
        &format!("{long}<urn:s> §] ."),
    ] {
        fails_at_mark(document).await;
        fails_at_mark(&format!("{MARK}{document}")).await;
    }
}

#[tokio::test]
async fn a_mark_elsewhere_is_not_skipped() {
    for document in [
        format!("{MARK}§{MARK}<urn:s> <urn:p> 1 ."),
        format!(" §{MARK}<urn:s> <urn:p> 1 ."),
        format!("\n§{MARK}<urn:s> <urn:p> 1 ."),
        format!("<urn:s> <urn:p> 1 .\n§{MARK}"),
    ] {
        fails_at_mark(&document).await;
    }
}

#[tokio::test]
async fn a_part_of_a_mark_is_an_error() {
    for document in [
        &b"\xEF"[..],
        b"\xEF\xBB",
        b"\xEF\xBB<urn:s> <urn:p> 1 .",
        b"\xEF<urn:s> <urn:p> 1 .",
    ] {
        for size in SIZES {
            let (items, error) = read(document, Syntax::Turtle, size).await;
            let (_, position) = error.expect("an error");
            assert_eq!(position, DocumentPosition::START);
            assert_eq!(items, []);
        }
    }
}
