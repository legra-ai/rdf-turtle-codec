//! A limit as high as it can be is no limit, and a real one refuses where it
//! says.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncRead, AsyncReadExt as _, ReadBuf};

fn reader<R: AsyncRead + Unpin>(input: R, syntax: Syntax, token_bytes: usize) -> TurtleReader<R> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(token_bytes).unwrap(),
        prefixes: usize::MAX,
    };
    let scope = Iri::parse("urn:x").unwrap().to_owned();
    TurtleReader::new(input, syntax, RdfVersion::V12, scope, limits)
}

/// How many items `reader` gives.
async fn count<R: AsyncRead + Unpin>(mut reader: TurtleReader<R>) -> Result<usize, ReadError> {
    let mut items = 0;
    while reader.next_item().await?.is_some() {
        items += 1;
    }
    Ok(items)
}

/// Every kind of token, in nine statements.
const STATEMENTS: &str = "ex:subject ex:predicate <http://example.org/o>, _:label, \"short\"@en-GB, \
    'x'^^ex:type, \"\"\"a long\nstring\"\"\", '''another''', 12.5e3, true, <<( ex:s a ex:o )>> .\n";

/// The document is larger than the window. Another start moves the places
/// where the window ends, so each kind of token is cut there.
#[tokio::test]
async fn the_highest_limits_accept_a_token_cut_by_the_window() {
    let window = TurtleReader::<&[u8]>::READ_AHEAD_BYTES;
    let repeats = 3 * window / STATEMENTS.len();
    let body = format!(
        "@prefix ex: <http://example.org/> .\n{}",
        STATEMENTS.repeat(repeats)
    );
    assert!(body.len() > 2 * window);
    for limit in [usize::MAX, usize::MAX - 1, usize::MAX - 2, usize::MAX - 6] {
        for syntax in [Syntax::Turtle, Syntax::TriG] {
            for start in 0..STATEMENTS.len() {
                let document = format!("{}{body}", " ".repeat(start));
                let reader = reader(document.as_bytes(), syntax, limit)
                    .with_nesting_limit(limit)
                    .with_triple_nesting_limit(limit);
                #[cfg(feature = "document-writer")]
                let reader = reader.with_comments(NonZeroUsize::new(limit).unwrap());
                assert_eq!(
                    count(reader).await.unwrap(),
                    9 * repeats,
                    "limit {limit}, {start} spaces first"
                );
            }
        }
    }
}

/// The same with every token cut at every byte.
#[tokio::test]
async fn the_highest_limits_accept_a_token_cut_at_every_byte() {
    let document = format!("@prefix ex: <http://example.org/> .\n{STATEMENTS}");
    for limit in [usize::MAX, usize::MAX - 1] {
        for cut in 0..=document.len() {
            let (first, second) = document.as_bytes().split_at(cut);
            let reader = reader(first.chain(second), Syntax::Turtle, limit);
            assert_eq!(
                count(reader).await.unwrap(),
                9,
                "limit {limit}, cut at {cut}"
            );
        }
    }
}

/// Gives `opening` and then `unit` without end, one byte a read.
struct Endless {
    opening: Vec<u8>,
    unit: u8,
    given: usize,
}

impl AsyncRead for &mut Endless {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        buffer.put_slice(&[*self.opening.get(self.given).unwrap_or(&self.unit)]);
        self.given += 1;
        Poll::Ready(Ok(()))
    }
}

/// A token that is too long for a limit of 100 bytes.
struct TooLong {
    before: &'static str,
    /// How the text of the token begins, and what it goes on with.
    first: &'static str,
    unit: char,
    after: &'static str,
    /// The longest text that is read. None if the grammar allows no text of
    /// that length.
    longest: Option<usize>,
    /// How many bytes of the text are read before it is refused without an
    /// end.
    unended: usize,
}

impl TooLong {
    const LIMIT: usize = 100;

    const fn new(
        before: &'static str,
        first: &'static str,
        unit: char,
        after: &'static str,
    ) -> Self {
        Self {
            before,
            first,
            unit,
            after,
            longest: Some(Self::LIMIT),
            unended: 0,
        }
    }

    const fn longest(mut self, longest: Option<usize>) -> Self {
        self.longest = longest;
        self
    }

    const fn unended(mut self, unended: usize) -> Self {
        self.unended = unended;
        self
    }

    /// The document in which the text has `length` characters.
    fn document(&self, length: usize) -> String {
        let text = self.first.chars().chain(std::iter::repeat(self.unit));
        let text = text.take(length).collect::<String>();
        format!("{}{text}{}", self.before, self.after)
    }
}

/// The lengths are those of version 0.0.59, whose sums could overflow.
#[tokio::test]
async fn a_real_limit_refuses_where_it_did() {
    for token in [
        TooLong::new("<", "urn:", 'a', "> <urn:p> <urn:o> .").unended(102),
        TooLong::new("<urn:s> <urn:p> \"", "", 'a', "\" .").unended(102),
        TooLong::new("<urn:s> <urn:p> \"\"\"", "", 'a', "\"\"\" .").unended(104),
        TooLong::new("<urn:s> <urn:p> _:", "", 'a', " .").unended(101),
        TooLong::new("<urn:s> <urn:p> ", "", '1', " .").unended(101),
        // The IRI that the name stands for is two bytes longer.
        TooLong::new("@prefix a: <urn:> . ", "a:", 'b', " <urn:p> <urn:o> .")
            .longest(Some(98))
            .unended(103),
        TooLong::new("<urn:s> <urn:p> \"a\"@", "", 'a', " .")
            .longest(None)
            .unended(106),
    ] {
        let before = token.before;
        if let Some(longest) = token.longest {
            for (length, read) in [(longest, true), (longest + 1, false)] {
                let document = token.document(length);
                let result =
                    count(reader(document.as_bytes(), Syntax::Turtle, TooLong::LIMIT)).await;
                match result {
                    Ok(items) => assert!(read && items == 1, "{before}: {length} is read"),
                    Err(ReadError::TokenLimit {
                        limit: TooLong::LIMIT,
                    }) => {
                        assert!(!read, "{before}: {length} is refused");
                    }
                    Err(error) => panic!("{before}: {error:?}"),
                }
            }
        }
        let mut source = Endless {
            opening: format!("{before}{}", token.first).into_bytes(),
            unit: token.unit as u8,
            given: 0,
        };
        let result = count(reader(&mut source, Syntax::Turtle, TooLong::LIMIT)).await;
        assert!(
            matches!(
                result,
                Err(ReadError::TokenLimit {
                    limit: TooLong::LIMIT
                })
            ),
            "{before}: {result:?}"
        );
        assert_eq!(source.given - before.len(), token.unended, "{before}");
    }
}
