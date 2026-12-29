//! What was read can be written with its labels.

use std::{
    collections::{BTreeSet, HashMap},
    num::NonZeroUsize,
};

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriterLimits};

const ROOM: NonZeroUsize = NonZeroUsize::new(4096).unwrap();

/// A node without a name as subject, as object and as list cell, and one
/// that is used twice under its label.
const DOCUMENT: &str = "[] <urn:p> [ <urn:q> 1 ] , ( 1 [] ) , _:x .\n_:x <urn:q> _:x , _:é.b-c .\n";

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:scope".to_owned()).unwrap()
}

struct Read {
    quads: Vec<Quad>,
    /// The labels of the nodes that the document doesn't name.
    implied: BTreeSet<String>,
}

impl Read {
    async fn from(text: &str) -> Self {
        let limits = ReadLimits {
            token_bytes: ROOM,
            prefixes: 0,
        };
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::TriG,
            RdfVersion::V12,
            scope(),
            limits,
        );
        let (mut quads, mut implied) = (Vec::new(), BTreeSet::new());
        while let Some(item) = reader.next_item().await.unwrap() {
            if let DatasetItem::Quad(quad) = item {
                for node in nodes(&quad) {
                    if reader.blank_node_origin(node).is_anonymous() {
                        implied.insert(node.label().to_owned());
                    }
                }
                quads.push(quad);
            }
        }
        Self { quads, implied }
    }

    fn labels(&self) -> BTreeSet<String> {
        let nodes = self.quads.iter().flat_map(nodes);
        nodes.map(|node| node.label().to_owned()).collect()
    }

    /// The nodes of each statement, numbered in order of appearance.
    fn numbered(&self) -> Vec<Vec<usize>> {
        let mut numbers = HashMap::new();
        let mut number = |node: &BlankNodeId| {
            let next = numbers.len();
            *numbers.entry(node.label().to_owned()).or_insert(next)
        };
        let quads = self.quads.iter();
        quads
            .map(|quad| nodes(quad).into_iter().map(&mut number).collect())
            .collect()
    }

    async fn write(&self) -> String {
        let limits = WriterLimits {
            item_bytes: ROOM,
            prefixes: 0,
        };
        let mut text = Vec::new();
        let mut writer = TurtleWriter::with_limits(&mut text, scope(), RdfVersion::V12, limits)
            .preserving_blank_node_labels();
        for quad in &self.quads {
            let item = DatasetItem::Quad(quad.clone());
            writer.write_dataset_item(&item).await.unwrap();
        }
        writer.finish().await.unwrap();
        String::from_utf8(text).unwrap()
    }

    /// The same statements, with numbers of this program for the nodes that
    /// the document doesn't name.
    fn with_own_numbers(mut self) -> Self {
        let mut numbers = HashMap::new();
        let mut renamed = |node: &BlankNodeId| {
            if !self.implied.contains(node.label()) {
                return node.clone();
            }
            let next = numbers.len();
            let number = numbers.entry(node.label().to_owned()).or_insert(next);
            BlankNodeId::try_new(scope(), format!("n{number}")).unwrap()
        };
        for quad in &mut self.quads {
            let subject = match quad.triple().subject() {
                Subject::BlankNode(node) => Subject::BlankNode(renamed(node)),
                other => other.clone(),
            };
            let object = match quad.triple().object() {
                Term::BlankNode(node) => Term::BlankNode(renamed(node)),
                other => other.clone(),
            };
            let triple = Triple::new(subject, quad.triple().predicate().clone(), object);
            *quad = Quad::new(triple, quad.graph().clone());
        }
        self
    }
}

fn nodes(quad: &Quad) -> Vec<&BlankNodeId> {
    let mut nodes = Vec::new();
    if let GraphName::BlankNode(node) = quad.graph() {
        nodes.push(node);
    }
    if let Subject::BlankNode(node) = quad.triple().subject() {
        nodes.push(node);
    }
    if let Term::BlankNode(node) = quad.triple().object() {
        nodes.push(node);
    }
    nodes
}

/// [`DOCUMENT`], and after it a statement for each of `labels`.
fn followed_by(labels: &BTreeSet<String>) -> String {
    let line = |label| format!("_:{label} <urn:p> 2 .\n");
    let lines: String = labels.iter().map(line).collect();
    format!("{DOCUMENT}[] {{ _:x <urn:p> [] }}\n{lines}")
}

#[tokio::test]
async fn a_document_can_be_written_with_the_labels_that_were_read() {
    let first = Read::from(&followed_by(&BTreeSet::new())).await;
    let again = Read::from(&first.write().await).await;
    assert_eq!(again.numbered(), first.numbered());
}

#[tokio::test]
async fn a_later_label_like_a_made_one_is_another_node() {
    let plain = Read::from(&followed_by(&BTreeSet::new())).await;
    let mut own = plain.implied.clone();
    assert!(!own.is_empty());
    for _ in 0..3 {
        let read = Read::from(&followed_by(&own)).await;
        let fresh = own.len() + plain.labels().len();
        assert_eq!(read.labels().len(), fresh, "{:?}", read.labels());
        assert_eq!(read.implied, plain.implied);
        let again = Read::from(&read.write().await).await;
        assert_eq!(again.numbered(), read.numbered());
        own.extend(read.labels().into_iter().filter(|it| it.starts_with("_-")));
    }
}

#[tokio::test]
async fn labels_of_the_document_stay_as_they_are() {
    let read = Read::from("_:x <urn:p> _:0 , _:_ , _:_anon0 , _:é.b-c , _:a-_ .").await;
    let expected = ["x", "0", "_", "_anon0", "é.b-c", "a-_"];
    assert_eq!(read.labels(), expected.map(str::to_owned).into());
}

#[tokio::test]
async fn every_read_gives_the_same_labels() {
    let text = followed_by(&BTreeSet::from(["_-0".to_owned()]));
    assert_eq!(Read::from(&text).await.quads, Read::from(&text).await.quads);
}

/// A program that must write the same file again numbers the nodes that the
/// document doesn't name, and keeps the labels of the document.
#[tokio::test]
async fn a_file_with_own_numbers_is_the_same_when_it_is_written_again() {
    let text = followed_by(&BTreeSet::new()).replace("[] {", "GRAPH <urn:g> {");
    let first = Read::from(&text).await.with_own_numbers().write().await;
    let second = Read::from(&first).await.with_own_numbers().write().await;
    assert_eq!(second, first);
}
