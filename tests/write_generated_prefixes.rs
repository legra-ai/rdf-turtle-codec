//! Prefixes that the writer makes up for namespaces without one.

use std::num::NonZeroUsize;

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{
    RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriteError, WriterLimits,
};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn statement(subject: &str, predicate: &str, object: &str) -> Triple {
    Triple::new(
        Subject::Iri(iri(subject)),
        iri(predicate),
        Term::Iri(iri(object)),
    )
}

fn writer(item_bytes: usize, prefixes: usize) -> TurtleWriter<Vec<u8>> {
    TurtleWriter::with_limits(
        Vec::new(),
        iri("urn:scope"),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: NonZeroUsize::new(item_bytes).unwrap(),
            prefixes,
        },
    )
}

fn known(bindings: &[(&str, &str)]) -> PrefixMap {
    let mut prefixes = PrefixMap::default();
    for (prefix, namespace) in bindings {
        let label = PrefixLabel::try_new((*prefix).to_owned()).unwrap();
        prefixes.declare(label, iri(namespace)).unwrap();
    }
    prefixes
}

async fn written(mut writer: TurtleWriter<Vec<u8>>, triples: &[Triple]) -> String {
    for triple in triples {
        writer.write_triple(triple).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_known_prefix_wins_and_its_label_is_never_made_up() {
    let known = known(&[
        ("orders", "https://a.org/x/"),
        ("ship", "https://a.org/ship#"),
    ]);
    let writer = writer(4096, 16)
        .with_known_prefixes(&known)
        .with_generated_prefixes(16);
    let text = written(
        writer,
        &[
            statement("https://b.org/orders/1a", "https://a.org/ship#to", "urn:x"),
            statement(
                "https://b.org/orders/b2",
                "https://a.org/ship#to",
                "https://a.org/x/y",
            ),
        ],
    )
    .await;
    assert_eq!(
        text,
        "PREFIX ship: <https://a.org/ship#>\nPREFIX b-orders: <https://b.org/orders/>\n\
         b-orders:1a ship:to <urn:x> .\n\
         PREFIX orders: <https://a.org/x/>\nb-orders:b2 ship:to orders:y .\n"
    );
}

#[tokio::test]
async fn beyond_the_maximum_names_are_written_in_full() {
    let triples = [
        statement(
            "https://a.org/a/s",
            "https://a.org/b/p",
            "https://a.org/c/o",
        ),
        statement(
            "https://a.org/c/s",
            "https://a.org/b/p",
            "https://a.org/a/o",
        ),
    ];
    let one = written(writer(4096, 16).with_generated_prefixes(1), &triples).await;
    assert_eq!(one.matches("PREFIX").count(), 1, "{one}");
    assert!(one.contains("<https://a.org/c/s>"), "{one}");
    let two = written(writer(4096, 2).with_generated_prefixes(16), &triples).await;
    assert_eq!(two.matches("PREFIX").count(), 2, "{two}");
    let none = written(writer(4096, 16).with_generated_prefixes(0), &triples).await;
    assert!(!none.contains("PREFIX"), "{none}");
}

#[tokio::test]
async fn an_iri_that_cannot_be_divided_stays_as_it_is() {
    let triples = [
        statement("urn:uuid:1", "https://a.org/v#", "https://a.org/v/a%20b"),
        statement("mailto:a@b.org", "https://a.org/v/(x)", "https://a.org/"),
    ];
    let text = written(writer(4096, 16).with_generated_prefixes(16), &triples).await;
    assert!(!text.contains("PREFIX"), "{text}");
}

#[tokio::test]
async fn a_datatype_and_a_graph_get_a_prefix_too() {
    let mut writer = writer(4096, 16).with_generated_prefixes(16);
    let value = Literal::typed("x".to_owned(), iri("https://a.org/types#t")).unwrap();
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Literal(value),
    );
    let quad = Quad::new(triple, GraphName::Iri(iri("https://a.org/graphs/g")));
    writer
        .write_dataset_item(&DatasetItem::Quad(quad))
        .await
        .unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(
        text,
        "PREFIX graphs: <https://a.org/graphs/>\nPREFIX types: <https://a.org/types#>\n\
         GRAPH graphs:g { <urn:s> <urn:p> \"x\"^^types:t . }\n"
    );
}

#[tokio::test]
async fn inside_an_anonymous_node_nothing_is_made_up() {
    let mut writer = writer(4096, 16).with_generated_prefixes(16);
    let subject = Subject::Iri(iri("https://a.org/a/s"));
    writer
        .begin_anonymous(&GraphName::<String>::Default, &subject, &iri("urn:p"))
        .await
        .unwrap();
    for object in ["https://a.org/a/o", "https://a.org/b/o"] {
        writer
            .write_property(&iri("urn:q"), &Term::Iri(iri(object)))
            .await
            .unwrap();
    }
    writer.end_anonymous().await.unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert!(text.contains("a:o , <https://a.org/b/o>"), "{text}");
}

#[tokio::test]
async fn a_refused_statement_leaves_the_document_usable() {
    let mut writer = writer(96, 4).with_generated_prefixes(4);
    let long = format!("https://a.org/a/{}", "x".repeat(100));
    let refused = writer
        .write_triple(&statement("https://a.org/b/s", "urn:p", &long))
        .await;
    assert!(matches!(refused, Err(WriteError::Limit { .. })));
    let text = written(writer, &[statement("https://a.org/b/s", "urn:p", "urn:o")]).await;
    assert_eq!(
        text,
        "PREFIX b: <https://a.org/b/>\nb:s <urn:p> <urn:o> .\n"
    );
}

/// Whatever is made up, the document says the same.
#[tokio::test]
async fn a_document_reads_back_as_the_same_statements() {
    let part = |n: usize| match n % 7 {
        0 => format!("https://www.example.org/ns/{}/v1#x{n}", n % 90),
        1 => format!("http://example.org/ns/{}/v1#x{n}", n % 90),
        2 => format!("https://example.org/{}/{n}", n % 50),
        3 => format!("urn:x:{n}"),
        4 => format!("https://xml.example/xml{}/a.{n}", n % 20),
        5 => format!("https://example.org/a/b/c/{}/d#-{n}", n % 30),
        _ => format!("https://example.org/{n}/"),
    };
    let triples: Vec<Triple> = (0..3_000)
        .map(|n| statement(&part(n / 3), &part(n * 5 + 1), &part(n * 11 + 2)))
        .collect();
    let known = known(&[
        ("ex", "https://example.org/"),
        ("xml1", "http://example.org/"),
    ]);
    for limit in [1, 20, 10_000] {
        let writer = writer(1 << 20, limit)
            .with_known_prefixes(&known)
            .with_generated_prefixes(limit);
        let text = written(writer, &triples).await;
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            ReadLimits {
                token_bytes: NonZeroUsize::new(1 << 20).unwrap(),
                prefixes: 20_000,
            },
        );
        let mut read = Vec::new();
        while let Some(item) = reader.next_item().await.unwrap() {
            let DatasetItem::Quad(quad) = item else {
                panic!("an empty graph")
            };
            read.push(quad.triple().clone());
        }
        assert_eq!(read, triples, "limit {limit}");
    }
}

#[tokio::test]
async fn a_second_document_starts_with_the_prefixes_of_the_first() {
    let known = known(&[("k", "https://a.org/k#"), ("unused", "https://a.org/u#")]);
    let triples = [
        statement("urn:s", "urn:p", "https://a.org/new/2"),
        statement("urn:s", "urn:p", "https://a.org/k#1"),
    ];
    let mut trial = writer(4096, 16)
        .with_known_prefixes(&known)
        .with_generated_prefixes(16);
    for triple in &triples {
        trial.write_triple(triple).await.unwrap();
    }
    let (_, prefixes) = trial.finish_with_prefixes().await.unwrap();
    // As many bytes as the longest item, without the declarations.
    let mut document = writer(80, 16).with_prefixes(&prefixes);
    for triple in &triples {
        document.write_triple(triple).await.unwrap();
    }
    let subject = Subject::Iri(iri("urn:s"));
    let default_graph = GraphName::<String>::Default;
    document
        .begin_anonymous(&default_graph, &subject, &iri("urn:q"))
        .await
        .unwrap();
    document
        .write_property(
            &iri("https://a.org/k#p"),
            &Term::Iri(iri("https://a.org/k#o")),
        )
        .await
        .unwrap();
    document.end_anonymous().await.unwrap();
    let text = String::from_utf8(document.finish().await.unwrap()).unwrap();
    assert_eq!(
        text,
        "PREFIX k: <https://a.org/k#>\nPREFIX new: <https://a.org/new/>\n\
         <urn:s> <urn:p> new:2 , k:1 ;\n    <urn:q> [ k:p k:o ] .\n"
    );
}

#[tokio::test]
async fn opening_declarations_follow_the_version_and_survive_a_refusal() {
    let prefixes = known(&[("a", "urn:a:"), ("b", "urn:b:"), ("c", "urn:c:")]);
    let limits = WriterLimits {
        item_bytes: NonZeroUsize::new(64).unwrap(),
        prefixes: 2,
    };
    let empty = TurtleWriter::with_limits(Vec::new(), iri("urn:scope"), RdfVersion::V12, limits)
        .with_prefixes(&prefixes);
    assert!(empty.finish().await.unwrap().is_empty());

    let mut writer =
        TurtleWriter::with_limits(Vec::new(), iri("urn:scope"), RdfVersion::V12, limits)
            .with_prefixes(&prefixes);
    let long = format!("urn:a:{}", "x".repeat(80));
    let refused = writer
        .write_triple(&statement("urn:s", "urn:p", &long))
        .await;
    assert!(matches!(refused, Err(WriteError::Limit { .. })));
    let text = written(writer, &[statement("urn:a:s", "urn:b:p", "urn:c:o")]).await;
    assert_eq!(
        text,
        "VERSION \"1.2\"\nPREFIX a: <urn:a:>\nPREFIX b: <urn:b:>\na:s b:p <urn:c:o> .\n"
    );
}

/// `a:b\/c` would be correct, but is hard to read.
#[tokio::test]
async fn a_deeper_namespace_gets_its_own_prefix() {
    let known = known(&[("ex", "https://a.org/")]);
    let writer = writer(4096, 3)
        .with_known_prefixes(&known)
        .with_generated_prefixes(2);
    let text = written(
        writer,
        &[
            statement("https://a.org/s", "urn:p", "https://a.org/one/x"),
            statement("https://a.org/s", "urn:p", "https://a.org/one/two/x"),
            statement("https://a.org/s", "urn:p", "https://a.org/one/three/x"),
            statement("https://a.org/s", "urn:p", "https://a.org/one/four/"),
        ],
    )
    .await;
    assert_eq!(
        text,
        "PREFIX ex: <https://a.org/>\nPREFIX one: <https://a.org/one/>\n\
         ex:s <urn:p> one:x .\n\
         PREFIX two: <https://a.org/one/two/>\n\
         ex:s <urn:p> two:x , one:three\\/x , one:four\\/ .\n"
    );
}

#[tokio::test]
async fn one_statement_stays_within_the_maximum() {
    let known = known(&[("k", "https://k.org/")]);
    let writer = writer(4096, 1)
        .with_known_prefixes(&known)
        .with_generated_prefixes(16);
    let text = written(
        writer,
        &[statement("https://a.org/a/s", "urn:p", "https://k.org/o")],
    )
    .await;
    assert_eq!(
        text,
        "PREFIX a: <https://a.org/a/>\na:s <urn:p> <https://k.org/o> .\n"
    );
}

/// An IRI first seen where nothing can be declared gets a prefix later.
#[tokio::test]
async fn an_iri_from_an_anonymous_node_gets_a_prefix_afterwards() {
    let mut writer = writer(4096, 16).with_generated_prefixes(16);
    let subject = Subject::Iri(iri("urn:s"));
    writer
        .begin_anonymous(&GraphName::<String>::Default, &subject, &iri("urn:p"))
        .await
        .unwrap();
    writer
        .write_property(&iri("urn:q"), &Term::Iri(iri("https://a.org/b/o")))
        .await
        .unwrap();
    writer.end_anonymous().await.unwrap();
    let text = written(writer, &[statement("urn:t", "urn:p", "https://a.org/b/o")]).await;
    assert_eq!(
        text,
        "<urn:s> <urn:p> [ <urn:q> <https://a.org/b/o> ] .\n\
         PREFIX b: <https://a.org/b/>\n<urn:t> <urn:p> b:o .\n"
    );
}
