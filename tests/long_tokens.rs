//! Long tokens that arrive in small pieces.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

/// Gives at most `size` bytes to a read.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let size = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(size);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// The items of `text` as text, and the error that ended them.
async fn read(text: &str, size: usize, limit: usize) -> (Vec<String>, Option<String>) {
    let source = Pieces {
        rest: text.as_bytes(),
        size,
    };
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(limit).unwrap(),
        prefixes: 4,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let mut reader = TurtleReader::new(source, Syntax::Turtle, RdfVersion::V12, scope, limits);
    let mut items = Vec::new();
    loop {
        match reader.next_item().await {
            Ok(Some(item)) => items.push(format!("{item:?}")),
            Ok(None) => return (items, None),
            Err(error) => return (items, Some(error.to_string())),
        }
    }
}

/// Objects with tokens that take about `length` bytes.
fn objects(length: usize) -> Vec<String> {
    let long = "a".repeat(length);
    vec![
        format!("\"{long}\""),
        format!("'{}'", "\\'\\\\\"é".repeat(length / 8)),
        format!("\"\"\"{}\"\"\"", "a\"\"\\\"\n".repeat(length / 6)),
        format!("<urn:{}>", "\\u00e9".repeat(length / 6)),
        format!("e:{}", "\\-.b:%20é".repeat(length / 10)),
        format!("_:{}", "a.b".repeat(length / 3)),
        format!("\"a\"@en-x{}--ltr", "-abcdefg".repeat(length / 8)),
        format!("\"a\"^^<urn:{long}>"),
        "1".repeat(length),
        format!("-1.{}e+10", "0".repeat(length)),
    ]
}

#[tokio::test]
async fn pieces_of_any_size_give_the_same_items() {
    for object in objects(700) {
        for end in [" .", ".", ",1.", "#c\n."] {
            let text =
                format!("@prefix e: <urn:e:> . <urn:s> <urn:p> {object}{end} <urn:t> e:q 2 .");
            let whole = read(&text, usize::MAX, 4096).await;
            assert!(whole.1.is_none(), "{:?} in {text}", whole.1);
            for size in [1, 7, 64, 100] {
                assert_eq!(read(&text, size, 4096).await, whole, "{size} {text}");
            }
        }
    }
}

#[tokio::test]
async fn an_error_in_a_long_token_does_not_depend_on_the_pieces() {
    let long = "a".repeat(700);
    for object in [
        format!("\"{long}\n{long}\""),
        format!("\"{long}"),
        format!("'''{long}''"),
        format!("<{long}"),
        format!("e:{long}!{long} "),
        format!("e:{long}\\"),
        format!("\"a\"@en-{long}!"),
        format!("1.{}.0", "0".repeat(700)),
    ] {
        let text = format!("@prefix e: <urn:e:> . <urn:s> <urn:p> {object}");
        let whole = read(&text, usize::MAX, 4096).await;
        assert!(whole.1.is_some(), "{text}");
        for size in [1, 7, 64, 100] {
            assert_eq!(read(&text, size, 4096).await, whole, "{size} {text}");
        }
    }
}

/// Scanning a token again from its start after each read would look at
/// 500 GB here, which takes minutes.
#[tokio::test]
async fn a_long_token_in_small_pieces_is_read_in_linear_time() {
    let text = format!("<urn:s> <urn:p> \"{}\" .", "x".repeat(8 << 20));
    let (items, error) = read(&text, 64, 16 << 20).await;
    assert_eq!((items.len(), error), (1, None));
}
