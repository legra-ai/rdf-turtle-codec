//! What it costs to read a document whose source never has a whole step.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use tokio::io::{AsyncRead, ReadBuf};

use crate::{RdfVersion, ReadLimits, Syntax, TurtleReader};

/// Delivers one byte at a time, and has nothing before each.
struct Bytes<'a> {
    rest: &'a [u8],
    has_paused: bool,
}

impl AsyncRead for Bytes<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.has_paused = !self.has_paused;
        if self.has_paused {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        if let Some((&byte, rest)) = self.rest.split_first() {
            buffer.put_slice(&[byte]);
            self.rest = rest;
        }
        Poll::Ready(Ok(()))
    }
}

/// The bytes of all terms that are written while `document` is read.
async fn written(document: &str) -> usize {
    let mut reader = TurtleReader::new(
        Bytes {
            rest: document.as_bytes(),
            has_paused: false,
        },
        Syntax::TriG,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(1 << 20).unwrap(),
            prefixes: 100,
        },
    );
    while reader.lend_item().await.unwrap().is_some() {}
    reader.core.store.written
}

/// A step runs again for each token that it waited for, and not for each piece
/// or for each step after it.
#[tokio::test]
async fn a_long_term_is_written_a_few_times() {
    let long = "x".repeat(20_000);
    for document in [
        format!("<urn:{long}> <urn:p> <urn:o> ."),
        format!("<urn:{long}> {} <urn:p> <urn:o> .", " ".repeat(10_000)),
        format!("<urn:{long}> #{}\n <urn:p> <urn:o> .", "c".repeat(10_000)),
        format!("<urn:{long}> {} a <urn:t> .", "<urn:p> 1 , 2 ;".repeat(500)),
        format!("_:{long} <urn:p> ( {} ) .", "1 ".repeat(1_000)),
        format!(
            "GRAPH <urn:{long}> {{ {} }}",
            "<urn:s> a <urn:o> .".repeat(500)
        ),
    ] {
        let short = document.len() - long.len();
        let written = written(&document).await;
        assert!(
            written <= 6 * (long.len() + short),
            "{written} bytes for {}",
            document.len()
        );
    }
}

/// Terms that an undone step let go come back, and those that it made go.
#[tokio::test]
async fn undone_steps_leave_no_terms_behind() {
    let document =
        "<urn:s> <urn:p> [ <urn:q> ( 1 <urn:o> [ ] ) ] , <<( _:a <urn:p> \"x\"@en )>> .\n";
    let slots = |repeat: usize| async move {
        let document = document.repeat(repeat);
        let mut reader = TurtleReader::new(
            Bytes {
                rest: document.as_bytes(),
                has_paused: false,
            },
            Syntax::TriG,
            RdfVersion::V12,
            Iri::parse_owned("urn:scope".to_owned()).unwrap(),
            ReadLimits {
                token_bytes: NonZeroUsize::new(1 << 16).unwrap(),
                prefixes: 100,
            },
        );
        while reader.lend_item().await.unwrap().is_some() {}
        reader.core.store.slots()
    };
    let (total, vacant) = slots(1).await;
    assert_eq!(total, vacant, "every term is released");
    assert_eq!(slots(50).await, (total, vacant));
}
