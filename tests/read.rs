use std::num::NonZeroUsize;
use std::task::Poll;

use iri_rfc3987::Iri;
use rdf_structural_model::{BaseDirection, DatasetItem, GraphName, LanguageTag, Literal, Term};
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncWriteExt, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limits(bytes: usize, prefixes: usize) -> ReadLimits {
    ReadLimits {
        token_bytes: NonZeroUsize::new(bytes).unwrap(),
        prefixes,
    }
}

#[tokio::test]
async fn yields_each_object_from_bounded_turtle_predicate_lists() {
    let text = b"@base <https://example.com/a/> . PREFIX ex: <../v#>\n        ex:s a ex:Kind; ex:p \"line\\nvalue\", <next>.";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 4),
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &GraphName::Default);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 3);
    assert_eq!(
        quads[0].triple().predicate(),
        &iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")
    );
    assert_eq!(
        quads[1].triple().predicate(),
        &iri("https://example.com/v#p")
    );
    assert_eq!(
        quads[1].triple().object(),
        &Term::Literal(Literal::string("line\nvalue"))
    );
    assert_eq!(
        quads[2].triple().object(),
        &Term::Iri(iri("https://example.com/a/next"))
    );
}

#[tokio::test]
async fn retains_named_graph_identity_and_empty_declarations() {
    let text = b"VERSION \"1.2\" GRAPH _:g {} _:g { _:g <urn:p> \"hi\"@en--rtl } {<urn:s> <urn:p> <urn:o>}";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 1),
    );
    let Some(DatasetItem::Graph(graph @ GraphName::BlankNode(_))) =
        reader.next_item().await.unwrap()
    else {
        panic!("expected blank graph")
    };
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected quad")
    };
    assert_eq!(quad.graph(), &graph);
    assert_eq!(
        quad.triple().object(),
        &Term::Literal(Literal::directional(
            "hi",
            LanguageTag::try_new("en".to_owned()).unwrap(),
            BaseDirection::Rtl
        ))
    );
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(GraphName::Default))
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn bounds_prefix_table_and_tokens() {
    let text = b"PREFIX a: <urn:a:> PREFIX b: <urn:b:> a:s a:p a:o.";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(32, 1),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::PrefixLimit { limit: 1 })
    ));
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));

    let (mut input, source) = duplex(64);
    input.write_all(b"<urn:never-closed").await.unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 1),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::TokenLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn fails_closed_on_truncation_and_unsupported_constructs() {
    for (syntax, text) in [
        (Syntax::Turtle, "<urn:s> <urn:p> <urn:o>"),
        (Syntax::Turtle, "GRAPH <urn:g> {}"),
        (Syntax::Turtle, "<urn:s> <urn:p> [ <urn:q> <urn:o> ] ."),
        (Syntax::Turtle, "<urn:s> <urn:p> \"hi\"@en--rtl."),
        (Syntax::TriG, "<urn:g> { <urn:s> <urn:p> <urn:o> ."),
    ] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            syntax,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(128, 1),
        );
        loop {
            match reader.next_item().await {
                Ok(Some(_)) => {}
                Err(_) => break,
                Ok(None) => panic!("accepted incomplete or unsupported input: {text}"),
            }
        }
    }
}

#[tokio::test]
async fn yields_before_eof_and_cancellation_stops_pending_read() {
    let (mut input, source) = duplex(64);
    input
        .write_all(b"<urn:s> <urn:p> <urn:o>, <urn:")
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    {
        let mut read = std::pin::pin!(reader.next_item());
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
}

#[tokio::test]
async fn trailing_period_does_not_count_against_a_maximum_length_name() {
    let mut reader = TurtleReader::new(
        b"<urn:s> <urn:p> _:123456.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 0),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected a triple");
    };
    let Term::BlankNode(blank) = quad.triple().object() else {
        panic!("expected a blank node");
    };
    assert_eq!(blank.label(), "123456");
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn applies_iri_limit_to_the_rdf_type_keyword() {
    let mut reader = TurtleReader::new(
        b"<urn:s> a <urn:o>.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::TokenLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn expands_local_names_with_internal_colons() {
    let mut reader = TurtleReader::new(
        b"PREFIX ex: <urn:ex:> ex:s <urn:p> ex:here:there.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 1),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected a triple");
    };
    assert_eq!(quad.triple().object(), &Term::Iri(iri("urn:ex:here:there")));
}

#[tokio::test]
async fn large_object_list_respects_fixed_read_ahead() {
    let (mut input, source) = duplex(16384);
    let document = format!("<urn:s> <urn:p> {}", "<urn:o>, ".repeat(2400));
    input
        .write_all(&document.as_bytes()[..16384])
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));

    let room = {
        let mut write = std::pin::pin!(input.write(document.as_bytes()));
        std::future::poll_fn(|cx| {
            let Poll::Ready(result) = write.as_mut().poll(cx) else {
                panic!("pull should consume one bounded buffer");
            };
            Poll::Ready(result.unwrap())
        })
        .await
    };
    assert_eq!(room, TurtleReader::<&[u8]>::READ_AHEAD_BYTES);
    let mut write = std::pin::pin!(input.write(b"more"));
    std::future::poll_fn(|cx| {
        assert!(write.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}
