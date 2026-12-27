//! A reference without a path takes the path of the base as it is written
//! (RFC 3986 section 5.2.2); every other relative one loses its dot segments.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, Subject, Term};
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

async fn terms(text: &str, base: Option<&str>) -> Vec<[String; 3]> {
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        ReadLimits {
            token_bytes: NonZeroUsize::new(64).unwrap(),
            prefixes: 4,
        },
    );
    if let Some(base) = base {
        reader = reader.with_base(iri(base)).unwrap();
    }
    let mut found = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        let triple = quad.triple();
        let (Subject::Iri(subject), Term::Iri(object)) = (triple.subject(), triple.object()) else {
            panic!("IRIs");
        };
        found.push([subject, triple.predicate(), object].map(|iri| iri.as_str().to_owned()));
    }
    found
}

#[tokio::test]
async fn a_base_keeps_its_dot_segments() {
    let expected = [
        [
            "http://e.org/a/../b",
            "http://e.org/a/../b#p",
            "http://e.org/a/../b?q",
        ],
        ["http://e.org/c", "http://e.org/c", "http://e.org/a/../b#o"],
    ];
    let statements = "PREFIX : <#> <> <#p> <?q> . <c> <../c> :o .";
    let base = "http://e.org/a/../b";
    assert_eq!(terms(statements, Some(base)).await, expected);
    let declared = format!("@base <{base}> . {statements}");
    assert_eq!(terms(&declared, None).await, expected);
}

/// What follows the last slash of the base is replaced before dot segments
/// are removed (RFC 3986 section 5.2.3), so `..` there goes nowhere.
#[tokio::test]
async fn a_last_segment_of_dots_in_the_base_is_replaced() {
    let expected = [
        [
            "http://e.org/a/b/x",
            "http://e.org/a/x",
            "http://e.org/a/b/y",
        ],
        [
            "http://e.org/a/b/..",
            "http://e.org/a/b/..#p",
            "http://e.org/a/b/z",
        ],
    ];
    let statements = "PREFIX : <> PREFIX d: <z> <x> <../x> <./y> . <> <#p> d: .";
    let base = "http://e.org/a/b/..";
    assert_eq!(terms(statements, Some(base)).await, expected);
    let declared = format!("@base <{base}> . {statements}");
    assert_eq!(terms(&declared, None).await, expected);
}
