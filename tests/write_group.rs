use std::num::NonZeroUsize;

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use rdf_turtle_codec::{
    RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriteError, WriterLimits,
};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn scope() -> Iri<String> {
    iri("urn:scope")
}

fn statement(subject: &str, predicate: &str, object: &str) -> Triple {
    Triple::new(
        Subject::Iri(iri(subject)),
        iri(predicate),
        Term::Iri(iri(object)),
    )
}

fn quad(graph: Option<&str>, triple: Triple) -> DatasetItem {
    let graph = graph.map_or(GraphName::Default, |name| GraphName::Iri(iri(name)));
    DatasetItem::Quad(Quad::new(triple, graph))
}

fn writer(output: &mut Vec<u8>) -> TurtleWriter<&mut Vec<u8>> {
    TurtleWriter::with_limits(
        output,
        scope(),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 2,
        },
    )
}

async fn read_back(text: &[u8], syntax: Syntax) -> Vec<DatasetItem> {
    let mut reader = TurtleReader::new(
        text,
        syntax,
        RdfVersion::V11,
        scope(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 2,
        },
    );
    let mut items = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        items.push(item);
    }
    items
}

#[tokio::test]
async fn consecutive_statements_share_subject_and_predicate() {
    let triples = [
        statement("urn:s", "urn:p", "urn:a"),
        statement("urn:s", "urn:p", "urn:b"),
        statement("urn:s", "urn:q", "urn:c"),
        statement("urn:t", "urn:q", "urn:c"),
    ];
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    for triple in &triples {
        writer.write_triple(triple).await.unwrap();
    }
    writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(output.clone()).unwrap(),
        concat!(
            "<urn:s> <urn:p> <urn:a> , <urn:b> ;\n",
            "    <urn:q> <urn:c> .\n",
            "<urn:t> <urn:q> <urn:c> .\n",
        )
    );
    let expected: Vec<_> = triples
        .into_iter()
        .map(|triple| quad(None, triple))
        .collect();
    assert_eq!(read_back(&output, Syntax::Turtle).await, expected);
}

#[tokio::test]
async fn named_graph_blocks_stay_open_while_the_graph_repeats() {
    let items = [
        quad(Some("urn:g"), statement("urn:s", "urn:p", "urn:a")),
        quad(Some("urn:g"), statement("urn:s", "urn:p", "urn:b")),
        quad(Some("urn:g"), statement("urn:t", "urn:p", "urn:a")),
        quad(Some("urn:h"), statement("urn:t", "urn:p", "urn:a")),
        quad(None, statement("urn:t", "urn:p", "urn:a")),
        quad(None, statement("urn:t", "urn:q", "urn:a")),
    ];
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    for item in &items {
        writer.write_dataset_item(item).await.unwrap();
    }
    let graph = GraphName::Iri(iri("urn:e"));
    writer
        .write_dataset_item(&DatasetItem::Graph(graph.clone()))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(output.clone()).unwrap(),
        concat!(
            "GRAPH <urn:g> { <urn:s> <urn:p> <urn:a> , <urn:b> .\n",
            "  <urn:t> <urn:p> <urn:a> . }\n",
            "GRAPH <urn:h> { <urn:t> <urn:p> <urn:a> . }\n",
            "<urn:t> <urn:p> <urn:a> ;\n",
            "    <urn:q> <urn:a> .\n",
            "GRAPH <urn:e> { }\n",
        )
    );
    let mut expected: Vec<_> = Vec::new();
    for item in items {
        if let DatasetItem::Quad(quad) = &item
            && let GraphName::Iri(_) = quad.graph()
            && !expected.contains(&DatasetItem::Graph(quad.graph().clone()))
        {
            expected.push(DatasetItem::Graph(quad.graph().clone()));
        }
        expected.push(item);
    }
    expected.push(DatasetItem::Graph(graph));
    assert_eq!(read_back(&output, Syntax::TriG).await, expected);
}

#[tokio::test]
async fn a_prefix_declaration_ends_the_open_statement() {
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    let triple = statement("urn:ex:s", "urn:ex:p", "urn:ex:o");
    writer.write_triple(&triple).await.unwrap();
    writer
        .write_prefix(&PrefixLabel::try_new("ex").unwrap(), &iri("urn:ex:"))
        .await
        .unwrap();
    writer.write_triple(&triple).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        concat!(
            "<urn:ex:s> <urn:ex:p> <urn:ex:o> .\n",
            "PREFIX ex: <urn:ex:>\n",
            "ex:s ex:p ex:o .\n",
        )
    );
}

#[tokio::test]
async fn a_refused_statement_leaves_the_open_statement_unchanged() {
    let mut output = Vec::new();
    let mut writer = writer(&mut output);
    writer
        .write_triple(&statement("urn:s", "urn:p", "urn:a"))
        .await
        .unwrap();
    let foreign = BlankNodeId::try_new(iri("urn:other"), "b".to_owned()).unwrap();
    let refused = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::BlankNode(foreign),
    );
    assert!(matches!(
        writer.write_triple(&refused).await,
        Err(WriteError::ForeignBlankScope)
    ));
    let literal = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Literal(Literal::string("q\"\u{85}\u{e9}")),
    );
    writer.write_triple(&literal).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "<urn:s> <urn:p> <urn:a> , \"q\\\"\\u0085\u{e9}\" .\n"
    );
}
