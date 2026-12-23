//! Blank node labels written as the caller chose them.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{
    RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriteError, WriterLimits,
};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:own"), label.to_owned()).unwrap()
}

fn link(subject: &BlankNodeId, object: Term) -> Triple {
    Triple::new(Subject::BlankNode(subject.clone()), iri("urn:p"), object)
}

fn writer(output: &mut Vec<u8>) -> TurtleWriter<&mut Vec<u8>> {
    TurtleWriter::with_limits(
        output,
        iri("urn:own"),
        RdfVersion::V12,
        WriterLimits {
            item_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 0,
        },
    )
    .preserving_blank_node_labels()
}

#[tokio::test]
async fn valid_labels_are_written_unchanged_in_every_position() {
    let labels = ["x", "0", "_anon0", "a.b-c", "é", "_"];
    let items: Vec<DatasetItem> = labels
        .iter()
        .map(|label| {
            let node = blank(label);
            let inner = Term::triple(link(&node, Term::BlankNode(node.clone())));
            DatasetItem::Quad(Quad::new(link(&node, inner), GraphName::BlankNode(node)))
        })
        .collect();
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    for item in &items {
        writer.write_dataset_item(item).await.unwrap();
    }
    writer.finish().await.unwrap();
    let text = String::from_utf8(output).unwrap();
    for label in labels {
        let expected =
            format!("GRAPH _:{label} {{ _:{label} <urn:p> <<( _:{label} <urn:p> _:{label} )>>");
        assert!(text.contains(&expected), "{text}");
    }

    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:own"),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 0,
        },
    );
    let mut read = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if matches!(item, DatasetItem::Quad(_)) {
            read.push(item);
        }
    }
    assert_eq!(read, items);
}

#[tokio::test]
async fn refused_nodes_write_nothing_and_do_not_stop_the_writer() {
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    for label in ["-a", "a.", ".a", "a b", "[]0", "a:b", "a>", "a\n"] {
        let error = writer
            .write_triple(&link(&blank(label), Term::Iri(iri("urn:o"))))
            .await
            .unwrap_err();
        assert!(matches!(error, WriteError::BlankNodeLabel), "{label}");
    }
    let foreign = BlankNodeId::try_new(iri("urn:other"), "x".to_owned()).unwrap();
    let error = writer
        .write_triple(&link(&blank("x"), Term::BlankNode(foreign)))
        .await
        .unwrap_err();
    assert!(matches!(error, WriteError::BlankNodeScope));
    writer
        .write_triple(&link(&blank("x"), Term::Iri(iri("urn:o"))))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "VERSION \"1.2\"\n_:x <urn:p> <urn:o> .\n"
    );
}
