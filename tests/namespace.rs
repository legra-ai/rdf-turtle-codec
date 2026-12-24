//! Prefix declarations, prefixed-name expansion, base resolution and IRI
//! abbreviation, all delegated to `iri-namespace`.

use std::num::NonZeroUsize;

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, Subject, Term, Triple};
use rdf_turtle_codec::{
    RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriteError, WriterLimits,
};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn label(value: &str) -> PrefixLabel<&str> {
    PrefixLabel::try_new(value).unwrap()
}

fn reader(text: &[u8], syntax: Syntax) -> TurtleReader<&[u8]> {
    TurtleReader::new(
        text,
        syntax,
        RdfVersion::V11,
        iri("urn:scope"),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 4,
        },
    )
}

fn writer() -> TurtleWriter<Vec<u8>> {
    TurtleWriter::with_limits(
        Vec::new(),
        iri("urn:scope"),
        RdfVersion::V11,
        WriterLimits {
            item_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 4,
        },
    )
}

async fn objects(text: &[u8], syntax: Syntax) -> Vec<Term> {
    let mut reader = reader(text, syntax);
    let mut out = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if let DatasetItem::Quad(quad) = item {
            out.push(quad.triple().object().clone());
        }
    }
    out
}

#[tokio::test]
async fn redeclared_prefix_replaces_binding_for_later_names() {
    for syntax in [Syntax::Turtle, Syntax::TriG] {
        let text = b"PREFIX ex: <urn:a:> <urn:s> <urn:p> ex:o .
            @prefix ex: <urn:b:> . <urn:s> <urn:p> ex:o .";
        assert_eq!(
            objects(text, syntax).await,
            [Term::Iri(iri("urn:a:o")), Term::Iri(iri("urn:b:o"))],
        );
    }
}

#[tokio::test]
async fn prefix_namespaces_and_iris_resolve_against_each_base() {
    let text = b"BASE <http://example.org/dir/doc#frag>
        PREFIX : <ns/> <s> <p> :o , <#f> , <../up> .
        BASE <http://other.test/> <s> <p> :o2 , <rel> .";
    assert_eq!(
        objects(text, Syntax::Turtle).await,
        [
            Term::Iri(iri("http://example.org/dir/ns/o")),
            Term::Iri(iri("http://example.org/dir/doc#f")),
            Term::Iri(iri("http://example.org/up")),
            Term::Iri(iri("http://example.org/dir/ns/o2")),
            Term::Iri(iri("http://other.test/rel")),
        ],
    );
}

#[tokio::test]
async fn undeclared_prefix_and_invalid_iri_fail() {
    let mut undeclared = reader(b"<urn:s> <urn:p> nope:o .", Syntax::Turtle);
    assert!(matches!(
        undeclared.next_item().await,
        Err(ReadError::Name(_))
    ));
    // Not a relative reference either, with or without a base.
    for base in ["", "BASE <urn:base:> "] {
        let text = format!("{base}<urn:s> <urn:p> <1a:b> .");
        let mut invalid = reader(text.as_bytes(), Syntax::Turtle);
        assert!(matches!(invalid.next_item().await, Err(ReadError::Name(_))));
    }
}

#[tokio::test]
async fn writer_escapes_local_names_and_falls_back_to_full_iris() {
    let mut writer = writer();
    writer
        .write_prefix(&label("ex"), &iri("urn:ex:"))
        .await
        .unwrap();
    for object in [
        "urn:ex:a/b?c=d&e",
        "urn:ex:-dash",
        "urn:ex:a\u{d7}b",
        "urn:other:x",
        "urn:ex:",
    ] {
        let triple = Triple::new(
            Subject::Iri(iri("urn:ex:s")),
            iri("urn:ex:p"),
            Term::Iri(iri(object)),
        );
        writer.write_triple(&triple).await.unwrap();
    }
    let text = writer.finish().await.unwrap();
    assert_eq!(
        String::from_utf8(text.clone()).unwrap(),
        concat!(
            "PREFIX ex: <urn:ex:>\n",
            "ex:s ex:p ex:a\\/b\\?c\\=d\\&e , ex:\\-dash , <urn:ex:a\u{d7}b> , ",
            "<urn:other:x> , ex: .\n",
        ),
    );
    assert_eq!(
        objects(&text, Syntax::Turtle).await,
        [
            Term::Iri(iri("urn:ex:a/b?c=d&e")),
            Term::Iri(iri("urn:ex:-dash")),
            Term::Iri(iri("urn:ex:a\u{d7}b")),
            Term::Iri(iri("urn:other:x")),
            Term::Iri(iri("urn:ex:")),
        ],
    );
}

#[tokio::test]
async fn writer_prefers_the_longest_matching_namespace() {
    let mut writer = writer();
    writer
        .write_prefix(&label("a"), &iri("urn:x:"))
        .await
        .unwrap();
    writer
        .write_prefix(&label("b"), &iri("urn:x:y/"))
        .await
        .unwrap();
    let triple = Triple::new(
        Subject::Iri(iri("urn:x:y/z")),
        iri("urn:x:p"),
        Term::Iri(iri("urn:x:y/")),
    );
    writer.write_triple(&triple).await.unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert!(text.ends_with("b:z a:p b: .\n"), "{text}");
}

#[tokio::test]
async fn writer_rejects_labels_that_are_not_turtle_prefixes() {
    let mut writer = writer();
    for bad in ["_x", "bad."] {
        assert!(matches!(
            writer.write_prefix(&label(bad), &iri("urn:x:")).await,
            Err(WriteError::InvalidPrefix)
        ));
    }
    assert!(writer.finish().await.unwrap().is_empty());
}
