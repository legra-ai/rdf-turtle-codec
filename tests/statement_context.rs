//! What a lent item tells about the document beside its terms: the origin
//! of its blank nodes and the statement it came from.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Subject, Term, Triple};
use rdf_turtle_codec::{
    BlankNodeOrigin, LentItem, MemoryBudget, RdfVersion, ReadLimits, Syntax, TurtleReader,
};

const REIFIES: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies";

fn reader(text: &str, syntax: Syntax) -> TurtleReader<&[u8]> {
    TurtleReader::new(
        text.as_bytes(),
        syntax,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(1 << 12).unwrap(),
            prefixes: 4,
        },
    )
}

/// Every blank node of an item as `label:origin`, in document order.
struct Nodes<'a> {
    item: LentItem<'a>,
    found: Vec<(String, BlankNodeOrigin)>,
}

impl<'a> Nodes<'a> {
    fn of(item: LentItem<'a>) -> Vec<(String, BlankNodeOrigin)> {
        let mut nodes = Self {
            item,
            found: Vec::new(),
        };
        match item.item() {
            DatasetItem::Graph(graph) => nodes.graph(&graph),
            DatasetItem::Quad(quad) => {
                nodes.triple(quad.triple());
                nodes.graph(quad.graph());
            }
        }
        nodes.found
    }

    fn blank(&mut self, blank: &BlankNodeId<&str>) {
        let origin = self.item.blank_node_origin(blank);
        self.found.push((blank.label().to_owned(), origin));
    }

    fn graph(&mut self, graph: &GraphName<&str>) {
        if let GraphName::BlankNode(blank) = graph {
            self.blank(blank);
        }
    }

    fn triple(&mut self, triple: &Triple<&str>) {
        if let Subject::BlankNode(blank) = triple.subject() {
            self.blank(blank);
        }
        match triple.object() {
            Term::BlankNode(blank) => self.blank(blank),
            Term::Triple(inner) => self.triple(inner),
            _ => {}
        }
    }
}

async fn nodes(text: &str) -> Vec<(String, BlankNodeOrigin)> {
    let mut reader = reader(text, Syntax::TriG);
    let mut found = Vec::new();
    while let Some(item) = reader.lend_item().await.unwrap() {
        found.extend(Nodes::of(item));
    }
    found
}

async fn origins(text: &str) -> Vec<BlankNodeOrigin> {
    nodes(text)
        .await
        .into_iter()
        .map(|(_, origin)| origin)
        .collect()
}

#[tokio::test]
async fn labels_in_the_document_are_told_from_implied_nodes() {
    use BlankNodeOrigin::{Anonymous, Labelled};
    for (text, expected) in [
        ("_:x <urn:p> <urn:o> .", vec![Labelled]),
        ("<urn:s> <urn:p> _:x .", vec![Labelled]),
        ("[] <urn:p> _:0 .", vec![Anonymous, Labelled]),
        ("[ <urn:p> _:b0 ] .", vec![Anonymous, Labelled]),
        // The cell twice, as the subject of rdf:first and rdf:rest, and as
        // the object of the enclosing statement.
        ("<urn:s> <urn:p> ( 1 ) .", vec![Anonymous; 3]),
        ("<urn:s> <urn:p> <urn:o> ~ .", vec![Anonymous]),
        ("<urn:s> <urn:p> <urn:o> ~ _:r .", vec![Labelled]),
        (
            "<urn:s> <urn:p> <urn:o> {| <urn:q> 1 |} .",
            vec![Anonymous; 2],
        ),
        ("<< <urn:s> <urn:p> <urn:o> >> .", vec![Anonymous]),
        (
            "<< <urn:s> <urn:p> _:x ~ _:r >> .",
            vec![Labelled, Labelled],
        ),
        (
            "<urn:s> <urn:p> <<( [] <urn:p> _:x )>> .",
            vec![Anonymous, Labelled],
        ),
        // The declaration, then the graph name of the statement.
        ("[] { _:s <urn:p> 1 }", vec![Anonymous, Labelled, Anonymous]),
        ("GRAPH _:g { }", vec![Labelled]),
    ] {
        assert_eq!(origins(text).await, expected, "{text}");
    }
}

#[tokio::test]
async fn a_label_like_a_generated_one_stays_the_documents_own() {
    let text = "_:_anon0 <urn:p> [] , _:anon0 , _:_-0 , _:_anon0 .";
    let nodes = nodes(text).await;
    let anonymous: Vec<_> = nodes
        .iter()
        .filter(|(_, origin)| origin.is_anonymous())
        .collect();
    assert_eq!(anonymous.len(), 1);
    assert_eq!(nodes[0], ("_anon0".to_owned(), BlankNodeOrigin::Labelled));
    assert_eq!(nodes.last(), Some(&nodes[0]));
    let mut labels: Vec<_> = nodes.iter().map(|(label, _)| label).collect();
    labels.sort_unstable();
    labels.dedup();
    assert_eq!(labels.len(), 4, "four different nodes: {nodes:?}");
}

#[tokio::test]
async fn an_owned_node_keeps_its_origin() {
    let mut reader = reader("[] <urn:p> _:x .", Syntax::Turtle);
    let item = reader.next_item().await.unwrap().unwrap();
    assert_eq!(reader.next_item().await.unwrap(), None);
    let triple = item.triple().unwrap();
    let (Subject::BlankNode(subject), Term::BlankNode(object)) =
        (triple.subject(), triple.object())
    else {
        panic!("expected two blank nodes")
    };
    assert!(reader.blank_node_origin(subject).is_anonymous());
    assert!(reader.blank_node_origin(object).is_labelled());
}

#[tokio::test]
async fn a_reified_triple_is_not_asserted() {
    for text in [
        "<< <urn:s> <urn:p> <urn:o> ~ <urn:id> >> .",
        "<< <urn:s> <urn:p> <urn:o> ~ <urn:id> >> <urn:q> 1 .",
        "<urn:a> <urn:q> << <urn:s> <urn:p> <urn:o> ~ <urn:id> >> .",
    ] {
        let mut reader = reader(text, Syntax::Turtle);
        let mut links = 0;
        while let Some(item) = reader.next_item().await.unwrap() {
            let triple = item.triple().unwrap();
            assert_ne!(triple.predicate().as_str(), "urn:p", "{text}");
            if triple.predicate().as_str() == REIFIES {
                links += 1;
                assert!(matches!(triple.subject(), Subject::Iri(id) if id.as_str() == "urn:id"));
                let Term::Triple(inner) = triple.object() else {
                    panic!("expected a triple term")
                };
                assert_eq!(inner.predicate().as_str(), "urn:p");
            }
        }
        assert_eq!(links, 1, "{text}");
    }
}

async fn ordinals(text: &str, syntax: Syntax, budget: usize) -> Vec<u64> {
    let mut reader = reader(text, syntax)
        .with_memory_budget(MemoryBudget::new(budget))
        .unwrap();
    let mut found = Vec::new();
    while let Some(item) = reader.lend_item().await.unwrap() {
        found.push(item.statement_ordinal().get());
    }
    found
}

#[tokio::test]
async fn triples_of_one_statement_share_its_ordinal() {
    let text = "PREFIX ex: <urn:>
        ex:a ex:p 1 , 2 ; ex:q 3 .
        BASE <http://example.org/>
        [ ex:p ( 1 [ ex:q 2 ] ) ] ex:r 3 .
        << ex:a ex:p 1 >> .
        ex:a ex:p 1 {| ex:q 2 |} .
        ex:b ex:p 1 .";
    assert_eq!(
        ordinals(text, Syntax::Turtle, 2048).await,
        [vec![0; 3], vec![1; 7], vec![2; 1], vec![3; 3], vec![4; 1]].concat()
    );
}

#[tokio::test]
async fn graph_blocks_and_their_statements_have_their_own_ordinals() {
    let text = "<urn:s> <urn:p> 1 .
        GRAPH <urn:g> { <urn:s> <urn:p> 1 , 2 . <urn:s> <urn:p> 3 }
        <urn:h> { } { <urn:s> <urn:p> 1 } <urn:s> <urn:p> 1 .";
    assert_eq!(
        ordinals(text, Syntax::TriG, 2048).await,
        [0, 1, 2, 2, 3, 4, 5, 6, 7]
    );
}

#[tokio::test]
async fn ordinals_do_not_depend_on_the_window() {
    let filler = "x".repeat(300);
    let text: String = (0..40)
        .map(|index| {
            format!(
                "<urn:s{index}> <urn:p> \"{filler}\" , [ <urn:q> ( {index} \"{filler}\" ) ] .\n"
            )
        })
        .collect();
    let expected: Vec<u64> = (0..40).flat_map(|index| [index; 7]).collect();
    for budget in [512, 2048, 1 << 16] {
        assert_eq!(ordinals(&text, Syntax::Turtle, budget).await, expected);
    }
}
