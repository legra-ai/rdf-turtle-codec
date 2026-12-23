//! Where a failed read says the document went wrong.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{
    DocumentPosition, MemoryBudget, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader,
};
use tokio::io::{AsyncRead, ReadBuf};

/// Delivers at most `size` bytes per read, then ends or fails.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    fail: bool,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.rest.is_empty() && self.fail {
            return Poll::Ready(Err(io::Error::other("lost")));
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

fn reader(source: Pieces<'_>, budget: usize) -> TurtleReader<Pieces<'_>> {
    TurtleReader::new(
        source,
        Syntax::TriG,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(1 << 12).unwrap(),
            prefixes: 4,
        },
    )
    .with_memory_budget(MemoryBudget::new(budget))
    .unwrap()
}

/// The error's text and position, the same for every division into reads.
async fn failure(text: &str) -> (String, DocumentPosition) {
    let mut found = None;
    for budget in [512, 2048, 1 << 16] {
        for size in [1, 3, 61, 509, usize::MAX] {
            let source = Pieces {
                rest: text.as_bytes(),
                size,
                fail: false,
            };
            let mut reader = reader(source, budget);
            assert_eq!(reader.error_position(), None);
            let error = loop {
                match reader.next_item().await {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("no error in {text}"),
                    Err(error) => break error,
                }
            };
            let position = reader.error_position().expect("a position");
            let this = (error.to_string(), position);
            assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
            assert_eq!(reader.error_position(), Some(position));
            let first = found.get_or_insert_with(|| this.clone());
            assert_eq!(*first, this, "budget {budget}, reads of {size}: {text}");
        }
    }
    found.unwrap()
}

/// Checks that reading fails where `§` stands, which is left out.
async fn fails_at_mark(marked: &str) {
    let (before, after) = marked.split_once('§').expect("a mark");
    let expected = DocumentPosition::START.after(before.as_bytes());
    let (error, position) = failure(&format!("{before}{after}")).await;
    assert_eq!(position, expected, "{error} in {marked}");
}

const FILLER: &str =
    "<urn:s> <urn:p> \"é\\n\" ; <urn:q> 'x', '''a\n\"b\r\n''' .\r\n# a ] comment\n";

#[tokio::test]
async fn the_position_is_the_failing_token() {
    for case in [
        "§] .",
        "<urn:s> <urn:p> §.",
        "<urn:s>\n<urn:p>\n§no:prefix .",
        "<urn:s> <urn:p> <urn:o> §<urn:x> .",
        "<urn:s> <urn:p> 1 ;\n  §1 2 .",
        "<urn:s> <urn:p> §<a b> .",
        "<urn:s> §<rel> 1 .",
        "<urn:s> <urn:p> §\"\"\"open\n\n",
        "<urn:s> <urn:p> §\"line\n\" .",
        "<urn:s> <urn:p> ( 1 §; ) .",
        "<urn:s> <urn:p> [ <urn:q> 1 §) .",
        "<urn:s> <urn:p> 1 §^ .",
        "PREFIX §1 <urn:x> .",
        "<urn:g> { §@prefix e: <urn:x> . }",
        "<urn:s> <urn:p> \"x\"§^^\"y\" .",
        "<urn:s> <urn:p> 1\n\n§",
        "<urn:s> <urn:p> 1 ;\n# end\n§",
        "<urn:s> <urn:p> ( 1\n§",
        "<urn:g> { <urn:s> <urn:p> 1 .\n§",
    ] {
        // `^^` is one token and its datatype another.
        let case = case.replace("§^^\"y\"", "^^§\"y\"");
        fails_at_mark(&case).await;
        fails_at_mark(&format!("{}{case}", FILLER.repeat(40))).await;
    }
}

#[tokio::test]
async fn long_gaps_between_tokens_count() {
    let spaces = " \r\n\t".repeat(400);
    let comment = format!("# {}\n", "é".repeat(1500));
    let long = "y".repeat(600);
    for gap in [&spaces, &comment] {
        let case = format!(
            "<urn:s>{gap}<urn:p>{gap}\"\"{gap}, ({gap}[]{gap}<<({gap}<urn:{long}>{gap}\
             <urn:p>{gap}'''{long}\n'''{gap})>>{gap}({gap}){gap}){gap};{gap}<urn:q>{gap}§] .{gap}"
        );
        fails_at_mark(&case).await;
        fails_at_mark(&format!("{}{case}", FILLER.repeat(9))).await;
    }
}

#[tokio::test]
async fn a_failed_source_has_no_position() {
    let source = Pieces {
        rest: b"<urn:s> <urn:p> 1 , ",
        size: 7,
        fail: true,
    };
    let mut reader = reader(source, 2048);
    let error = loop {
        if let Err(error) = reader.next_item().await {
            break error;
        }
    };
    assert!(matches!(error, ReadError::Io(_)));
    assert_eq!(reader.error_position(), None);
}
