//! Every token must read the same whichever byte the input pauses after.

use std::{
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

/// A source that hands over one byte per read.
struct ByteByByte<'a> {
    rest: &'a [u8],
}

impl AsyncRead for ByteByByte<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some((&first, rest)) = self.rest.split_first() {
            buf.put_slice(&[first]);
            self.rest = rest;
        }
        Poll::Ready(Ok(()))
    }
}

const DOCUMENT: &str = "@prefix ex: <http://example.org/vocab#> .\n\
    @base <http://example.org/base/> .\n\
    ex:s a ex:C ; ex:p _:b1 , [] , [ ex:q _:b2 ] , ( 1 2.5 3e1 -4 ) ;\n\
    ex:l \"one\"@en , 'two' , \"\"\"three\"\"\" , \"4\"^^ex:t , true , false ;\n\
    ex:r <rel> , <http://example.org/abs> , ex:a\\.b .\n\
    _:b3 ex:p _:b4 .\n\
    { _:b5 ex:p _:b6 } ex:g { ex:s ex:p ex:o }\n";

async fn read_all<R: AsyncRead + Unpin>(source: R) -> Vec<DatasetItem> {
    let mut reader = TurtleReader::new(
        source,
        Syntax::TriG,
        RdfVersion::V11,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 4,
        },
    );
    let mut items = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        items.push(item);
    }
    items
}

#[tokio::test]
async fn reads_the_same_items_when_input_arrives_one_byte_at_a_time() {
    let whole = read_all(DOCUMENT.as_bytes()).await;
    let pieces = read_all(ByteByByte {
        rest: DOCUMENT.as_bytes(),
    })
    .await;
    assert_eq!(pieces, whole);
    assert_eq!(
        whole
            .iter()
            .filter(|item| matches!(item, DatasetItem::Quad(_)))
            .count(),
        26
    );
}
