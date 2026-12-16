use std::{num::NonZeroUsize, task::Poll};

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriteError};
use tokio::io::{AsyncReadExt, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn label(value: &str) -> PrefixLabel<&str> {
    PrefixLabel::try_new(value).unwrap()
}

fn scope() -> Iri<String> {
    iri("urn:private-scope")
}

fn limit(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn triple(object: Term) -> Triple {
    Triple::new(Subject::Iri(iri("urn:s")), iri("urn:p"), object)
}

#[tokio::test]
async fn writes_absolute_terms_and_escapes_lexical_form() {
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(&mut output, scope(), RdfVersion::V11, limit(128));
    writer
        .write_triple(&triple(Term::Literal(Literal::string("a\"\n\\\0"))))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(output, b"<urn:s> <urn:p> \"a\\\"\\n\\\\\\u0000\" .\n");
}

#[tokio::test]
async fn preserves_empty_named_graph_and_scoped_graph_label() {
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(&mut output, scope(), RdfVersion::V12, limit(128));
    let graph = GraphName::BlankNode(BlankNodeId::try_new(scope(), "a b".to_owned()).unwrap());
    writer
        .write_dataset_item(&DatasetItem::Graph(graph.clone()))
        .await
        .unwrap();
    writer
        .write_dataset_item(&DatasetItem::Quad(Quad::new(
            triple(Term::Iri(iri("urn:o"))),
            graph,
        )))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        output,
        b"VERSION \"1.2\"\nGRAPH _:b612062 { }\nGRAPH _:b612062 { <urn:s> <urn:p> <urn:o> . }\n"
    );
}

#[tokio::test]
async fn rejects_over_budget_statement_before_writing() {
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(&mut output, scope(), RdfVersion::V11, limit(8));
    assert!(matches!(
        writer.write_triple(&triple(Term::Iri(iri("urn:o")))).await,
        Err(WriteError::Limit { limit: 8 })
    ));
    assert!(output.is_empty());
}

#[tokio::test]
async fn a_pending_sink_backpressures_and_cancellation_stops_future_writes() {
    let (sink, mut consumer) = duplex(4);
    let mut writer = TurtleWriter::new(sink, scope(), RdfVersion::V11, limit(128));
    let statement = triple(Term::Iri(iri("urn:o")));
    {
        let mut pending = std::pin::pin!(writer.write_triple(&statement));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(
        writer.write_triple(&statement).await,
        Err(WriteError::Stopped)
    ));
    let mut bytes = [0; 4];
    consumer.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"<urn");
}

#[tokio::test]
async fn version_and_scope_refusals_leave_the_sink_usable() {
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(&mut output, scope(), RdfVersion::V11, limit(128));
    let nested = triple(Term::Iri(iri("urn:o")));
    assert!(matches!(
        writer
            .write_triple(&triple(Term::triple(nested.clone())))
            .await,
        Err(WriteError::RequiresRdf12)
    ));
    let foreign = BlankNodeId::try_new(iri("urn:other"), "b".to_owned()).unwrap();
    assert!(matches!(
        writer.write_triple(&triple(Term::BlankNode(foreign))).await,
        Err(WriteError::ForeignBlankScope)
    ));
    writer.write_triple(&nested).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(output, b"<urn:s> <urn:p> <urn:o> .\n");
}

#[tokio::test]
async fn emits_prefixes_with_legal_compact_names_and_preserves_dataset_terms() {
    use rdf_turtle_codec::{ReadLimits, Syntax, TurtleReader, WriterLimits};

    let namespace = "https://example.test/";
    let nested = Triple::new(
        Subject::Iri(iri("https://example.test/ns/a")),
        iri("https://example.test/ns/p"),
        Term::Iri(iri("https://example.test/ns/a%2Fb")),
    );
    let statement = Triple::new(
        Subject::Iri(iri("https://example.test/ns/a")),
        iri("https://example.test/p"),
        Term::triple(nested),
    );
    let graph = GraphName::Iri(iri("https://example.test/ns/g"));
    let quad = DatasetItem::Quad(Quad::new(statement, graph.clone()));
    let mut writer = TurtleWriter::with_limits(
        Vec::new(),
        scope(),
        RdfVersion::V12,
        WriterLimits {
            item_bytes: limit(160),
            prefixes: 2,
        },
    );
    writer
        .write_prefix(&label(""), &iri(namespace))
        .await
        .unwrap();
    writer
        .write_prefix(&label("n"), &iri("https://example.test/ns/"))
        .await
        .unwrap();
    writer.write_dataset_item(&quad).await.unwrap();
    let output = writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output),
        concat!(
            "VERSION \"1.2\"\n",
            "PREFIX : <https://example.test/>\n",
            "PREFIX n: <https://example.test/ns/>\n",
            "GRAPH n:g { n:a :p <<( n:a n:p n:a%2Fb )>> . }\n",
        ),
    );
    let mut reader = TurtleReader::new(
        output.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        scope(),
        ReadLimits {
            token_bytes: limit(160),
            prefixes: 2,
        },
    );
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph))
    );
    assert_eq!(reader.next_item().await.unwrap(), Some(quad));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn escapes_local_punctuation_and_applies_prefix_rebinding() {
    use rdf_turtle_codec::WriterLimits;

    let mut writer = TurtleWriter::with_limits(
        Vec::new(),
        scope(),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: limit(256),
            prefixes: 1,
        },
    );
    writer
        .write_prefix(&label("ex"), &iri("https://example.test/"))
        .await
        .unwrap();
    let statement = Triple::new(
        Subject::Iri(iri("https://example.test/")),
        iri("https://example.test/p"),
        Term::Iri(iri("https://example.test/ends.")),
    );
    writer.write_triple(&statement).await.unwrap();
    writer
        .write_prefix(&label("ex"), &iri("https://example.test/new/"))
        .await
        .unwrap();
    writer.write_triple(&statement).await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&writer.finish().await.unwrap()),
        concat!(
            "PREFIX ex: <https://example.test/>\n",
            "ex: ex:p ex:ends\\. .\n",
            "PREFIX ex: <https://example.test/new/>\n",
            "<https://example.test/> <https://example.test/p> <https://example.test/ends.> .\n",
        ),
    );
}

#[tokio::test]
async fn failed_prefix_registration_does_not_write_or_change_bindings() {
    use rdf_turtle_codec::WriterLimits;

    let mut writer = TurtleWriter::with_limits(
        Vec::new(),
        scope(),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: limit(48),
            prefixes: 1,
        },
    );
    assert!(matches!(
        writer.write_prefix(&label("bad."), &iri("urn:x:")).await,
        Err(WriteError::InvalidPrefix)
    ));
    writer
        .write_prefix(&label("ex"), &iri("urn:original:"))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_prefix(&label("other"), &iri("urn:x:")).await,
        Err(WriteError::PrefixLimit { limit: 1 })
    ));
    assert!(matches!(
        writer
            .write_prefix(
                &label("ex"),
                &iri("urn:over:long:replacement:namespace:for:test:")
            )
            .await,
        Err(WriteError::Limit { limit: 48 })
    ));
    writer
        .write_triple(&triple(Term::Iri(iri("urn:original:item"))))
        .await
        .unwrap();
    assert_eq!(
        writer.finish().await.unwrap(),
        b"PREFIX ex: <urn:original:>\n<urn:s> <urn:p> ex:item .\n"
    );
}

#[tokio::test]
async fn a_cancelled_prefix_write_stops_later_statement_writes() {
    use rdf_turtle_codec::WriterLimits;

    let (sink, mut consumer) = duplex(4);
    let mut writer = TurtleWriter::with_limits(
        sink,
        scope(),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: limit(64),
            prefixes: 1,
        },
    );
    let namespace = iri("urn:ns:");
    {
        let ex = label("ex");
        let mut pending = std::pin::pin!(writer.write_prefix(&ex, &namespace));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(
        writer
            .write_triple(&triple(Term::Iri(iri("urn:ns:item"))))
            .await,
        Err(WriteError::Stopped)
    ));
    let mut bytes = [0; 4];
    consumer.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"PREF");
}
