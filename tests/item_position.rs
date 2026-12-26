//! Where the reader says an item is.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{
    DocumentPosition, MemoryBudget, RdfVersion, ReadLimits, Syntax, TurtleReader,
};
use tokio::io::{AsyncRead, ReadBuf};

/// Delivers at most `size` bytes per read, then ends or fails.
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

/// Checks that the items of `marked` are where each `§` stands, which are
/// left out, for every division into reads.
async fn items_at_marks(marked: &str) {
    let mut text = String::new();
    let mut expected = Vec::new();
    for (index, part) in marked.split('§').enumerate() {
        if index > 0 {
            expected.push(DocumentPosition::START.after(text.as_bytes()));
        }
        text.push_str(part);
    }
    let end = DocumentPosition::START.after(text.as_bytes());
    for budget in [512, 2048, 1 << 16] {
        for size in [1, 2, 3, 5, 61, 64, 127, 509, usize::MAX] {
            let source = Pieces {
                rest: text.as_bytes(),
                size,
            };
            let mut reader = reader(source, budget);
            assert_eq!(reader.position(), DocumentPosition::START);
            let mut found = Vec::new();
            while reader.next_item().await.expect(&text).is_some() {
                found.push(reader.position());
            }
            assert_eq!(found, expected, "budget {budget}, reads of {size}: {text}");
            assert_eq!(reader.position(), end, "{text}");
        }
    }
}

const FILLER: &str =
    "<urn:s> <urn:p> §\"é\\n\" ;\n <urn:q> §'x'\r\n , §'''a\n\"b\r\n''' .\n# a ] é\n";

#[tokio::test]
async fn an_item_is_where_its_last_term_is() {
    for case in [
        "<urn:s> <urn:p>\n §<urn:o>\n .\n",
        "<urn:s> <urn:p>\n \"2026-02-30\"^^§<urn:date>\n .\n",
        "<urn:s> <urn:p>\n \"a\"§@en\n ; <urn:q>\n §1\n , §1.5e3 , §true .\n",
        "PREFIX e: <urn:>\n e:s e:p §e:o , \n§_:b\n.",
        "<urn:s> <urn:p> []\n§.\n",
        "[ <urn:p>\n §1\n ] .",
        "GRAPH _:g\n§{ <urn:s> <urn:p>\n §1\n }\n",
    ] {
        items_at_marks(case).await;
        items_at_marks(&format!("{}{case}", FILLER.repeat(41))).await;
    }
}

#[tokio::test]
async fn an_item_with_nested_values_is_where_it_is_complete() {
    for case in [
        "<urn:s> <urn:p> [ <urn:q>\n §1\n ]\n§.\n",
        "<urn:s> <urn:p> (\n §§1\n §<urn:x>\n §)\n§.\n",
        "<urn:s> <urn:p>\n §§1\n {| <urn:q>\n §2\n |} .\n",
        "<urn:s> <urn:p>\n §1\n ~\n §<urn:r>\n .\n",
        "<urn:s> <urn:p>\n <<\n <urn:a> <urn:b>\n 1\n ~ _:r §>>\n §.\n",
        "<urn:s> <urn:p>\n <<( <urn:a> <urn:b>\n 1 )>>\n§.\n",
    ] {
        items_at_marks(case).await;
        items_at_marks(&format!("{}{case}", FILLER.repeat(41))).await;
    }
}

#[tokio::test]
async fn after_an_error_it_is_the_position_of_the_error() {
    let source = Pieces {
        rest: b"<urn:s> <urn:p> 1 .\n<urn:s> \n1 .",
        size: 7,
    };
    let mut reader = reader(source, 512);
    while matches!(reader.next_item().await, Ok(Some(_))) {}
    assert_eq!(reader.position().line().get(), 3);
    assert_eq!(Some(reader.position()), reader.error_position());
}
