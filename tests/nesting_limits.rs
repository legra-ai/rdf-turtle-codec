//! How deep structures nest: the two limits, their defaults, and what the
//! deepest documents take.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GeneralizedTriple, Term, Triple};
use rdf_turtle_codec::{
    DocumentPosition, MemoryBudget, Nesting, RdfVersion, ReadError, ReadLimits, Syntax,
    TurtleReader, TurtleWriter,
};
use tokio::io::{AsyncRead, ReadBuf};

const NODES: usize = TurtleReader::<&[u8]>::DEFAULT_NESTING_LIMIT;
const TRIPLES: usize = TurtleReader::<&[u8]>::MAX_TRIPLE_NESTING;

/// Delivers at most `size` bytes per read, and has nothing ready in between.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    ready: bool,
}

impl<'a> Pieces<'a> {
    fn new(text: &'a str, size: usize) -> Self {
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

fn reader<R: AsyncRead + Unpin>(source: R) -> TurtleReader<R> {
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

async fn read_all<R: AsyncRead + Unpin>(
    reader: &mut TurtleReader<R>,
) -> Result<Vec<DatasetItem>, ReadError> {
    let mut items = Vec::new();
    while let Some(item) = reader.next_item().await? {
        items.push(item);
    }
    Ok(items)
}

/// `open`, `levels` times, around `inner`, each ended by `close`.
fn nest(levels: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

fn triple_term(levels: usize) -> String {
    nest(levels, "<<( <urn:s> <urn:p> ", "1", " )>>")
}

async fn refused(mut reader: TurtleReader<&[u8]>, nesting: Nesting, limit: usize) {
    match read_all(&mut reader).await {
        Err(ReadError::NestingLimit {
            nesting: found,
            limit: configured,
        }) => assert_eq!((found, configured), (nesting, limit)),
        other => panic!("{:?}", other.map(|items| items.len())),
    }
}

#[tokio::test]
async fn property_lists_and_collections_reach_the_default_together() {
    for (open, close, per_level) in [
        ("[ <urn:p> ", " ]", 1),
        ("( ", " )", 2),
        ("[ <urn:p> ( ", " ) ]", 3),
    ] {
        let structures = open.matches(['[', '(']).count();
        let levels = NODES / structures;
        let text = format!("<urn:s> <urn:p> {} .", nest(levels, open, "1", close));
        let items = read_all(&mut reader(text.as_bytes())).await.unwrap();
        assert_eq!(items.len(), per_level * levels + 1, "{open}");

        let text = format!("<urn:s> <urn:p> {}", open.repeat(levels + 1));
        refused(reader(text.as_bytes()), Nesting::Nodes, NODES).await;
    }
}

#[tokio::test]
async fn triple_structures_reach_their_own_limit() {
    let annotated = nest(TRIPLES - 1, "{| <urn:q> 2 ", "", " |}");
    for text in [
        format!("<urn:s> <urn:p> {} .", triple_term(TRIPLES)),
        format!(
            "{} <urn:p> 1 .",
            nest(TRIPLES, "<< ", "<urn:s> <urn:p> 1", " >> <urn:p> 1")
                .strip_suffix(" <urn:p> 1")
                .unwrap()
        ),
        format!("<urn:s> <urn:p> 1 {annotated} ."),
        format!("<urn:s> <urn:p> {} ~ <urn:r> .", triple_term(TRIPLES - 1)),
    ] {
        read_all(&mut reader(text.as_bytes()))
            .await
            .unwrap_or_else(|error| panic!("{error}: {text}"));
    }
    for text in [
        format!("<urn:s> <urn:p> {} .", triple_term(TRIPLES + 1)),
        "<< ".repeat(TRIPLES + 1),
        format!("<urn:s> <urn:p> 1 {}", "{| <urn:q> 2 ".repeat(TRIPLES + 1)),
        format!("<urn:s> <urn:p> {} ~ <urn:r> .", triple_term(TRIPLES)),
        format!(
            "{}<urn:s> <urn:p> {}",
            "<< ".repeat(2),
            triple_term(TRIPLES - 1)
        ),
    ] {
        refused(reader(text.as_bytes()), Nesting::Triples, TRIPLES).await;
    }
}

/// Neither kind takes levels of the other.
#[tokio::test]
async fn the_kinds_are_counted_apart() {
    let inner = nest(
        TRIPLES - 1,
        "<< ",
        &format!("<urn:s> <urn:p> {}", triple_term(1)),
        " >> <urn:p> 1",
    );
    let inner = inner.strip_suffix(" <urn:p> 1").unwrap();
    let text = format!("<urn:s> <urn:p> {} .", nest(NODES, "( ", inner, " )"));
    read_all(&mut reader(text.as_bytes())).await.unwrap();
}

/// A short name can stand for a long predicate, and every open level holds
/// the one that leads to it.
#[tokio::test]
async fn open_levels_hold_bounded_text() {
    const LIMIT: usize = 4 << 20;
    let namespace = format!("urn:{}", "x".repeat(4000));
    let long = |text: &str| format!("PREFIX p: <{namespace}> <urn:s> <urn:p> {text} .");
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(8192).unwrap(),
        prefixes: 4,
    };
    let reader = |text: String| async move {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V12,
            Iri::parse_owned("urn:scope".to_owned()).unwrap(),
            limits,
        );
        read_all(&mut reader).await.map(|items| items.len())
    };
    // The outermost 64 levels do not count, and one more follows below.
    let fits = 63 + LIMIT / (namespace.len() + 1);
    let nested = nest(fits, "[ p:a ", "1", " ]");
    // Closed levels hold nothing.
    let text = long(&format!("{nested} , {nested}"));
    assert_eq!(reader(text).await.unwrap(), 2 * (fits + 1));
    match reader(long(&nest(fits + 1, "[ p:a ", "[ ]", " ]"))).await {
        Ok(items) => assert_eq!(items, fits + 2),
        Err(error) => panic!("{error}"),
    }
    match reader(long(&nest(fits + 2, "[ p:a ", "1", " ]"))).await {
        Err(ReadError::NestedTextLimit { limit }) => assert_eq!(limit, LIMIT),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_limits_are_the_callers() {
    for limit in [0, 1, 7, 40] {
        let fits = format!("<urn:s> <urn:p> {} .", nest(limit, "[ <urn:p> ", "1", "]"));
        let mut allowed = reader(fits.as_bytes()).with_nesting_limit(limit);
        assert_eq!(read_all(&mut allowed).await.unwrap().len(), limit + 1);

        let before = format!("<urn:s> <urn:p> {}", "[ <urn:p> ".repeat(limit));
        let text = format!("{before}[ <urn:p> 1");
        let mut deeper = reader(text.as_bytes()).with_nesting_limit(limit);
        assert!(read_all(&mut deeper).await.is_err());
        assert_eq!(
            deeper.error_position(),
            Some(DocumentPosition::START.after(before.as_bytes()))
        );
        let again = reader(text.as_bytes()).with_nesting_limit(limit);
        refused(again, Nesting::Nodes, limit).await;
    }
    let term = format!("<urn:s> <urn:p> {} .", triple_term(3));
    let allowed = reader(term.as_bytes()).with_triple_nesting_limit(3);
    assert!(read_all(&mut { allowed }).await.is_ok());
    let lower = reader(term.as_bytes()).with_triple_nesting_limit(2);
    refused(lower, Nesting::Triples, 2).await;
    let deeper = format!("<urn:s> <urn:p> {} .", triple_term(TRIPLES + 1));
    let unlimited = reader(deeper.as_bytes()).with_triple_nesting_limit(usize::MAX);
    refused(unlimited, Nesting::Triples, TRIPLES).await;
}

#[test]
fn the_error_says_what_nests_too_deep() {
    let message = |nesting| ReadError::NestingLimit { nesting, limit: 7 }.to_string();
    assert_eq!(
        message(Nesting::Nodes),
        "property lists and collections nest deeper than 7 levels"
    );
    assert_eq!(
        message(Nesting::Triples),
        "triple terms, reified triples and annotations nest deeper than 7 levels"
    );
}

/// A step that stalls copies only the innermost structures; what it leaves
/// out must come back unchanged at every division of the document.
#[tokio::test]
async fn deep_documents_read_alike_in_any_pieces() {
    let mixed = "[ <urn:long:predicate> \"é\" , _:b ; <urn:q> ( 1 [] <urn:x> ";
    let inner = format!(
        "<< _:r <urn:p> {} ~ <urn:r> >> , [ ] , () , {} ~ {{| <urn:a> ( 2 ( ) ) , {} |}}",
        triple_term(5),
        triple_term(TRIPLES - 1),
        nest(20, "[ <urn:deep> ", "3", " ]"),
    );
    let deep = nest(
        150,
        mixed,
        &format!("[ <urn:in> {inner} ]"),
        " ( [] ) ) ; ; ]",
    );
    let text = format!(
        "PREFIX e: <urn:e:> <urn:s> <urn:p> {deep} , {} . e:g {{ {} e:p {deep} }} e:s e:p {deep} .",
        nest(200, "( ", "e:o", " )"),
        nest(90, "[ e:p ", "e:o", " ]"),
    );
    let expected = read_all(&mut reader(text.as_bytes())).await.unwrap();
    for size in [1, 2, 7, 64, 509, 4096] {
        for budget in [512, 1 << 16] {
            let mut pieces = reader(Pieces::new(&text, size))
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let items = read_all(&mut pieces).await.unwrap();
            assert!(items == expected, "reads of {size}, budget {budget}");
        }
    }
}

/// Everything a program does with the deepest accepted documents, on a
/// thread with a 2 MiB stack.
#[test]
fn the_deepest_documents_fit_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(async {
                    let term = nest(NODES, "[ <urn:p> ", &triple_term(TRIPLES), " ]");
                    let reified = nest(TRIPLES, "<< ", "<urn:s> <urn:p> 1", " >> <urn:p> 1");
                    let text = format!("{reified} . <urn:s> <urn:p> {term} .");
                    let mut deepest = 0;
                    let mut writer = TurtleWriter::new(
                        Vec::new(),
                        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
                        RdfVersion::V12,
                        NonZeroUsize::new(1 << 14).unwrap(),
                    );
                    let mut items = reader(text.as_bytes());
                    let mut count = 0;
                    while let Some(lent) = items.lend_item().await.unwrap() {
                        writer.write_dataset_item(&lent.item()).await.unwrap();
                        count += 1;
                    }
                    let written = writer.finish().await.unwrap();
                    let items = read_all(&mut reader(text.as_bytes())).await.unwrap();
                    let again = read_all(&mut reader(&written[..])).await.unwrap();
                    assert_eq!((items.len(), again.len()), (count, count));
                    for item in items {
                        let DatasetItem::Quad(quad) = item else {
                            unreachable!("only statements")
                        };
                        let triple = quad.triple().clone();
                        assert!(triple == *quad.triple());
                        deepest = deepest.max(depth(&triple));
                        if depth(&triple) == TRIPLES {
                            assert!(!format!("{triple:?}").is_empty());
                            let general = GeneralizedTriple::from(triple.clone());
                            assert_eq!(general.clone(), general);
                            assert_eq!(Triple::try_from(general).unwrap(), triple);
                            let hashed: std::collections::HashSet<_> =
                                [triple.clone(), triple].into();
                            assert_eq!(hashed.len(), 1);
                        }
                    }
                    assert_eq!(deepest, TRIPLES);
                });
        })
        .unwrap()
        .join()
        .unwrap();
}

fn depth(mut triple: &Triple) -> usize {
    let mut depth = 0;
    while let Term::Triple(inner) = triple.object() {
        triple = inner;
        depth += 1;
    }
    depth
}
