use std::{num::NonZeroUsize, task::Poll};

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriteError};
use tokio::io::{AsyncReadExt, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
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
