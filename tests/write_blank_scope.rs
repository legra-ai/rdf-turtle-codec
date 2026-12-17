//! Blank nodes from several scopes stay distinct in one written document.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, Subject, Term, Triple};
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn blank(scope: &str, label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri(scope), label.to_owned()).unwrap()
}

fn link(object: &BlankNodeId) -> Triple {
    Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::BlankNode(object.clone()),
    )
}

async fn write(objects: &[BlankNodeId]) -> String {
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(
        &mut output,
        iri("urn:own"),
        RdfVersion::V11,
        NonZeroUsize::new(256).unwrap(),
    );
    for object in objects {
        writer.write_triple(&link(object)).await.unwrap();
    }
    writer.finish().await.unwrap();
    String::from_utf8(output).unwrap()
}

async fn read_objects(text: &str) -> Vec<BlankNodeId> {
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:read"),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 2,
        },
    );
    let mut objects = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        let triple = item.triple().expect("expected a triple");
        let Term::BlankNode(object) = triple.object() else {
            panic!("expected a blank object")
        };
        objects.push(object.clone());
    }
    objects
}

#[tokio::test]
async fn blank_nodes_of_foreign_scopes_are_written_with_the_scope_in_the_label() {
    let text = write(&[blank("urn:own", "x"), blank("urn:a", "x")]).await;
    assert_eq!(
        text, "<urn:s> <urn:p> _:b78 , _:b75726e3a61_78 .\n",
        "own scope keeps the plain hex label; a foreign scope prefixes its hex"
    );
}

#[tokio::test]
async fn equal_labels_of_different_scopes_never_collide() {
    // The own-scope label spells out a foreign scope, the separator and its
    // label, so only the separator keeps the two encodings apart.
    let nodes = [
        blank("urn:own", "x"),
        blank("urn:a", "x"),
        blank("urn:b", "x"),
        blank("urn:own", "urn:a_x"),
        blank("urn:a", "x"),
    ];
    let objects = read_objects(&write(&nodes).await).await;
    assert_eq!(objects.len(), nodes.len());
    for (left, left_node) in nodes.iter().enumerate() {
        for (right, right_node) in nodes.iter().enumerate() {
            assert_eq!(
                objects[left] == objects[right],
                left_node == right_node,
                "nodes {left} and {right}"
            );
        }
    }
}

#[tokio::test]
async fn subjects_with_equal_labels_of_different_scopes_are_not_grouped() {
    let subjects = [
        blank("urn:a", "x"),
        blank("urn:b", "x"),
        blank("urn:own", "x"),
    ];
    let mut output = Vec::new();
    let mut writer = TurtleWriter::new(
        &mut output,
        iri("urn:own"),
        RdfVersion::V11,
        NonZeroUsize::new(256).unwrap(),
    );
    for subject in &subjects {
        let triple = Triple::new(
            Subject::BlankNode(subject.clone()),
            iri("urn:p"),
            Term::Iri(iri("urn:o")),
        );
        writer.write_triple(&triple).await.unwrap();
    }
    writer.finish().await.unwrap();
    let text = String::from_utf8(output).unwrap();
    assert_eq!(
        text,
        "_:b75726e3a61_78 <urn:p> <urn:o> .\n\
         _:b75726e3a62_78 <urn:p> <urn:o> .\n\
         _:b78 <urn:p> <urn:o> .\n",
        "each scope's subject opens its own statement"
    );
}
