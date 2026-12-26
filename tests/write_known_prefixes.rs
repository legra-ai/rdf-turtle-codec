//! Prefixes that the writer declares just before their first use.

use std::num::NonZeroUsize;

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{RdfVersion, TurtleWriter, WriteError, WriterLimits};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn label(value: &str) -> PrefixLabel<String> {
    PrefixLabel::try_new(value.to_owned()).unwrap()
}

fn known(bindings: &[(&str, &str)]) -> PrefixMap {
    let mut prefixes = PrefixMap::default();
    for (prefix, namespace) in bindings {
        prefixes.declare(label(prefix), iri(namespace)).unwrap();
    }
    prefixes
}

fn statement(subject: &str, predicate: &str, object: &str) -> Triple {
    Triple::new(
        Subject::Iri(iri(subject)),
        iri(predicate),
        Term::Iri(iri(object)),
    )
}

fn quad(graph: &str, triple: Triple) -> DatasetItem {
    DatasetItem::Quad(Quad::new(triple, GraphName::Iri(iri(graph))))
}

fn writer(item_bytes: usize, prefixes: usize, known: &PrefixMap) -> TurtleWriter<Vec<u8>> {
    TurtleWriter::with_limits(
        Vec::new(),
        iri("urn:scope"),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: NonZeroUsize::new(item_bytes).unwrap(),
            prefixes,
        },
    )
    .with_known_prefixes(known)
}

async fn text(writer: TurtleWriter<Vec<u8>>) -> String {
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

#[tokio::test]
async fn declares_each_prefix_once_just_before_its_first_use() {
    let known = known(&[("a", "urn:a:"), ("b", "urn:b:"), ("c", "urn:c:")]);
    let mut writer = writer(256, 8, &known);
    for triple in [
        statement("urn:a:s", "urn:a:p", "urn:a:o"),
        statement("urn:a:s", "urn:a:p", "urn:a:o2"),
        statement("urn:a:s", "urn:b:p", "urn:a:o"),
        statement("urn:a:s", "urn:b:q", "urn:b:o"),
    ] {
        writer.write_triple(&triple).await.unwrap();
    }
    assert_eq!(
        text(writer).await,
        "PREFIX a: <urn:a:>\na:s a:p a:o , a:o2 .\n\
         PREFIX b: <urn:b:>\na:s b:p a:o ;\n    b:q b:o .\n"
    );
}

#[tokio::test]
async fn a_number_or_a_type_needs_no_prefix() {
    let known = known(&[
        ("xsd", "http://www.w3.org/2001/XMLSchema#"),
        ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ]);
    let mut writer = writer(256, 8, &known);
    let typed = |lexical: &str, datatype: &str| {
        Term::Literal(
            Literal::typed(
                lexical.to_owned(),
                iri(&format!("http://www.w3.org/2001/XMLSchema#{datatype}")),
            )
            .unwrap(),
        )
    };
    let subject = || Subject::Iri(iri("urn:s"));
    writer
        .write_triple(&statement(
            "urn:s",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            "urn:C",
        ))
        .await
        .unwrap();
    writer
        .write_triple(&Triple::new(subject(), iri("urn:p"), typed("1", "integer")))
        .await
        .unwrap();
    writer
        .write_triple(&Triple::new(
            subject(),
            iri("urn:p"),
            typed("2026", "gYear"),
        ))
        .await
        .unwrap();
    assert_eq!(
        text(writer).await,
        "<urn:s> a <urn:C> ;\n    <urn:p> 1 .\n\
         PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>\n<urn:s> <urn:p> \"2026\"^^xsd:gYear .\n"
    );
}

#[tokio::test]
async fn a_declaration_ends_the_graph_block() {
    let known = known(&[("a", "urn:a:"), ("b", "urn:b:")]);
    let mut writer = writer(256, 8, &known);
    for item in [
        quad("urn:g", statement("urn:a:s", "urn:a:p", "urn:a:o")),
        quad("urn:g", statement("urn:b:s", "urn:a:p", "urn:a:o")),
        quad("urn:g", statement("urn:b:t", "urn:a:p", "urn:a:o")),
    ] {
        writer.write_dataset_item(&item).await.unwrap();
    }
    assert_eq!(
        text(writer).await,
        "PREFIX a: <urn:a:>\nGRAPH <urn:g> { a:s a:p a:o . }\n\
         PREFIX b: <urn:b:>\nGRAPH <urn:g> { b:s a:p a:o .\n  b:t a:p a:o . }\n"
    );
}

#[tokio::test]
async fn beyond_the_limit_names_are_written_in_full() {
    let known = known(&[("a", "urn:a:"), ("b", "urn:b:")]);
    let mut writer = writer(256, 1, &known);
    for object in ["urn:b:o", "urn:a:o"] {
        writer
            .write_triple(&statement("urn:a:s", "urn:b:p", object))
            .await
            .unwrap();
    }
    assert_eq!(
        text(writer).await,
        "PREFIX a: <urn:a:>\na:s <urn:b:p> <urn:b:o> , a:o .\n"
    );
}

#[tokio::test]
async fn inside_an_anonymous_node_only_declared_prefixes_are_used() {
    let known = known(&[("a", "urn:a:"), ("b", "urn:b:")]);
    let mut writer = writer(256, 8, &known);
    let (s, p, q) = (Subject::Iri(iri("urn:a:s")), iri("urn:a:p"), iri("urn:b:q"));
    writer
        .begin_anonymous(&GraphName::<String>::Default, &s, &p)
        .await
        .unwrap();
    writer
        .write_property(&q, &Term::Iri(iri("urn:a:o")))
        .await
        .unwrap();
    writer.end_anonymous().await.unwrap();
    writer
        .write_triple(&statement("urn:b:s", "urn:b:q", "urn:a:o"))
        .await
        .unwrap();
    assert_eq!(
        text(writer).await,
        "PREFIX a: <urn:a:>\na:s a:p [ <urn:b:q> a:o ] .\n\
         PREFIX b: <urn:b:>\nb:s b:q a:o .\n"
    );
}

#[tokio::test]
async fn a_refused_statement_leaves_no_declaration_behind() {
    let known = known(&[("a", "urn:a:"), ("b", "urn:b:")]);
    let mut writer = writer(64, 1, &known);
    let long = format!("urn:a:{}", "x".repeat(80));
    let refused = writer
        .write_triple(&statement("urn:a:s", "urn:a:p", &long))
        .await;
    assert!(matches!(refused, Err(WriteError::Limit { .. })));
    // The refused statement did not use up the one declaration.
    writer
        .write_triple(&statement("urn:b:s", "urn:b:p", "urn:b:o"))
        .await
        .unwrap();
    assert_eq!(text(writer).await, "PREFIX b: <urn:b:>\nb:s b:p b:o .\n");
}

#[tokio::test]
async fn an_explicit_declaration_wins_over_a_known_prefix() {
    let known = known(&[("a", "urn:a:")]);
    let mut writer = writer(256, 8, &known);
    writer
        .write_prefix(&PrefixLabel::try_new("a").unwrap(), &iri("urn:other:"))
        .await
        .unwrap();
    writer
        .write_triple(&statement("urn:a:s", "urn:other:p", "urn:other:o"))
        .await
        .unwrap();
    let text = text(writer).await;
    assert!(text.ends_with("<urn:a:s> a:p a:o .\n"), "{text}");
    assert_eq!(text.matches("PREFIX").count(), 1, "{text}");
}

#[tokio::test]
async fn the_longest_namespace_wins_among_many() {
    let mut bindings: Vec<(String, String)> = (0..200)
        .map(|n| (format!("p{n}"), format!("urn:n{n}:")))
        .collect();
    bindings.push(("deep".to_owned(), "urn:n7:deep:".to_owned()));
    let mut prefixes = PrefixMap::default();
    for (prefix, namespace) in &bindings {
        prefixes.declare(label(prefix), iri(namespace)).unwrap();
    }
    let mut writer = writer(256, 8, &prefixes);
    for _ in 0..2 {
        writer
            .write_triple(&statement("urn:n7:s", "urn:n7:deep:p", "urn:n8:o"))
            .await
            .unwrap();
    }
    assert_eq!(
        text(writer).await,
        "PREFIX p7: <urn:n7:>\nPREFIX deep: <urn:n7:deep:>\nPREFIX p8: <urn:n8:>\n\
         p7:s deep:p p8:o , p8:o .\n"
    );
}
