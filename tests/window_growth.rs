//! The window grows for a source that fixes a read's size when it begins.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{MemoryBudget, RdfVersion, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, ReadBuf};

/// Answers each read a few polls after it began, with no more bytes than
/// there was room for then, as `tokio::fs::File` does.
struct Deferred<'a> {
    rest: &'a [u8],
    /// The size of the read under way and the polls until it ends.
    read: Option<(usize, usize)>,
    largest: usize,
}

impl AsyncRead for &mut Deferred<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.read {
            Some((size, 0)) => {
                let (now, rest) = self.rest.split_at(size.min(buffer.remaining()));
                buffer.put_slice(now);
                self.rest = rest;
                self.read = None;
                return Poll::Ready(Ok(()));
            }
            Some((size, polls)) => self.read = Some((size, polls - 1)),
            None => {
                let size = self.rest.len().min(buffer.remaining());
                self.largest = self.largest.max(size);
                self.read = Some((size, 3));
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

async fn largest_read(document: &str, budget: MemoryBudget) -> usize {
    let mut source = Deferred {
        rest: document.as_bytes(),
        read: None,
        largest: 0,
    };
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 8,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    let mut reader = TurtleReader::new(&mut source, Syntax::Turtle, RdfVersion::V11, scope, limits)
        .with_memory_budget(budget)
        .unwrap();
    while reader.lend_item().await.unwrap().is_some() {}
    drop(reader);
    source.largest
}

#[tokio::test]
async fn reads_grow_to_the_budget_while_the_parser_frees_room() {
    let document: String = (0..20_000)
        .map(|index| format!("<urn:s{index}> <urn:p> \"value {index}\" .\n"))
        .collect();
    let default = TurtleReader::<&[u8]>::DEFAULT_MEMORY_BUDGET;
    assert!(largest_read(&document, default).await <= default.bytes());
    let budget = MemoryBudget::new(64 * 1024);
    let largest = largest_read(&document, budget).await;
    assert!(
        (budget.bytes() / 2..=budget.bytes()).contains(&largest),
        "the largest read was {largest} bytes"
    );
}
