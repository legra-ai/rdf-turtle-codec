//! Readers and documents for the tests of nesting.

#![allow(dead_code, reason = "each test file uses only some of these")]

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{Nesting, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

pub const DEFAULT_TRIPLES: usize = TurtleReader::<&[u8]>::DEFAULT_TRIPLE_NESTING_LIMIT;
pub const TRIPLES: usize = TurtleReader::<&[u8]>::MAX_TRIPLE_NESTING;

/// Delivers at most `size` bytes per read, and has nothing ready in between.
pub struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    ready: bool,
}

impl<'a> Pieces<'a> {
    pub fn new(text: &'a str, size: usize) -> Self {
        Self {
            rest: text.as_bytes(),
            size,
            ready: false,
        }
    }
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.ready = !self.ready;
        if !self.ready {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// A reader with the highest limit for triple terms.
pub fn reader<R: AsyncRead + Unpin>(source: R) -> TurtleReader<R> {
    default_reader(source).with_triple_nesting_limit(TRIPLES)
}

pub fn default_reader<R: AsyncRead + Unpin>(source: R) -> TurtleReader<R> {
    TurtleReader::new(
        source,
        Syntax::TriG,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 4,
        },
    )
}

pub async fn read_all<R: AsyncRead + Unpin>(
    reader: &mut TurtleReader<R>,
) -> Result<Vec<DatasetItem>, ReadError> {
    let mut items = Vec::new();
    while let Some(item) = reader.next_item().await? {
        items.push(item);
    }
    Ok(items)
}

/// `open`, `levels` times, around `inner`, each ended by `close`.
pub fn nest(levels: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

pub fn triple_term(levels: usize) -> String {
    nest(levels, "<<( <urn:s> <urn:p> ", "1", " )>>")
}

pub async fn refused(mut reader: TurtleReader<&[u8]>, nesting: Nesting, limit: usize) {
    match read_all(&mut reader).await {
        Err(ReadError::NestingLimit {
            nesting: found,
            limit: configured,
        }) => assert_eq!((found, configured), (nesting, limit)),
        other => panic!("{:?}", other.map(|items| items.len())),
    }
}
