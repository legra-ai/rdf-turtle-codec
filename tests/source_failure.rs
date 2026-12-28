//! A source that fails must not take back what was already read from it,
//! whichever moment its failure is known.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

/// A source that hands over its bytes at once and then fails, either without
/// a wait or after one.
struct Failing<'a> {
    bytes: &'a [u8],
    waits: bool,
}

impl AsyncRead for Failing<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.bytes.is_empty() {
            if std::mem::take(&mut self.waits) {
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            return Poll::Ready(Err(io::Error::other("the source failed")));
        }
        let (now, rest) = self.bytes.split_at(self.bytes.len().min(buf.remaining()));
        buf.put_slice(now);
        self.bytes = rest;
        Poll::Ready(Ok(()))
    }
}

/// How many statements are read of `document` before its source fails. The
/// failure is the reported error, also when it cuts a statement off.
async fn statements(syntax: Syntax, document: &str, waits: bool) -> usize {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 4,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let source = Failing {
        bytes: document.as_bytes(),
        waits,
    };
    let mut reader = TurtleReader::new(source, syntax, RdfVersion::V11, scope, limits);
    let mut read = 0;
    loop {
        match reader.next_item().await {
            Ok(Some(DatasetItem::Quad(_))) => read += 1,
            Ok(Some(_)) => {}
            Err(ReadError::Io(error)) => {
                assert_eq!(error.to_string(), "the source failed");
                assert_eq!(reader.error_position(), None);
                return read;
            }
            other => panic!("expected the failure of the source, got {other:?}"),
        }
    }
}

async fn check(syntax: Syntax, documents: &[(&str, usize)]) {
    for (document, expected) in documents {
        for waits in [false, true] {
            let read = statements(syntax, document, waits).await;
            assert_eq!(read, *expected, "{syntax:?}, waits {waits}: {document}");
        }
    }
}

#[tokio::test]
async fn statements_are_read_before_the_failure_is_reported() {
    let documents = [
        ("", 0),
        ("<urn:a> <urn:b> <urn:c> .", 1),
        ("<urn:a> <urn:b> <urn:c> .\n# a comment without an end", 1),
        // Cut off in a token, between tokens and in a nested node.
        ("<urn:a> <urn:b> <urn:c> .\n<urn:d> <urn:e> <urn", 1),
        ("<urn:a> <urn:b> <urn:c> .\n<urn:d> <urn:e>", 1),
        ("<urn:a> <urn:b> <urn:c> .\n<urn:d> <urn:e> \"text", 1),
        (
            "<urn:a> <urn:b> <urn:c> , <urn:d> .\n<urn:e> a <urn:f> .\n<urn:g>",
            3,
        ),
        ("<urn:a> <urn:b", 0),
    ];
    check(Syntax::Turtle, &documents).await;
    check(Syntax::TriG, &documents).await;
}

#[tokio::test]
async fn statements_of_a_graph_are_read_before_the_failure_is_reported() {
    let documents = [
        (
            "<urn:g> { <urn:a> <urn:b> <urn:c> . <urn:d> <urn:e> <urn",
            1,
        ),
        ("<urn:g> { <urn:a> <urn:b> <urn:c> }\n<urn:h> { <urn:a>", 1),
    ];
    check(Syntax::TriG, &documents).await;
}
