//! The prefixes a document declares, as the reader reports them.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader};

fn reader(text: &str, syntax: Syntax) -> TurtleReader<&[u8]> {
    TurtleReader::new(
        text.as_bytes(),
        syntax,
        RdfVersion::V11,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 4,
        },
    )
}

/// The bindings, in label order.
fn declared(reader: &TurtleReader<&[u8]>) -> Vec<(String, String)> {
    let mut found: Vec<_> = reader
        .prefixes()
        .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
        .collect();
    found.sort();
    found
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(label, namespace)| ((*label).to_owned(), (*namespace).to_owned()))
        .collect()
}

#[tokio::test]
async fn every_directive_form_is_reported_after_the_document() {
    for syntax in [Syntax::Turtle, Syntax::TriG] {
        let mut reader = reader(
            "@base <http://example.org/dir/> . @prefix a: <urn:a:> . \
             PREFIX : <ns/> a:s a:p :o . @prefix unused: <urn:unused:> .",
            syntax,
        );
        assert!(declared(&reader).is_empty());
        while reader.next_item().await.unwrap().is_some() {}
        assert_eq!(
            declared(&reader),
            pairs(&[
                ("", "http://example.org/dir/ns/"),
                ("a", "urn:a:"),
                ("unused", "urn:unused:"),
            ]),
        );
    }
}

#[tokio::test]
async fn a_redeclared_prefix_reports_its_current_namespace() {
    let mut reader = reader(
        "PREFIX a: <urn:one:> a:s a:p a:o . PREFIX a: <urn:two:> a:s a:p a:o .",
        Syntax::Turtle,
    );
    reader.next_item().await.unwrap().unwrap();
    assert_eq!(declared(&reader), pairs(&[("a", "urn:one:")]));
    while reader.next_item().await.unwrap().is_some() {}
    assert_eq!(declared(&reader), pairs(&[("a", "urn:two:")]));
}

#[tokio::test]
async fn prefixes_before_a_syntax_error_stay_available() {
    let mut reader = reader("PREFIX a: <urn:a:> a:s a:p ] .", Syntax::Turtle);
    assert!(reader.next_item().await.is_err());
    assert_eq!(declared(&reader), pairs(&[("a", "urn:a:")]));
}
