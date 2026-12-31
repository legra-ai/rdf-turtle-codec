//! An IRI that a prefix or the base makes longer than it is written has a
//! limit of its own.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

const MOST: usize = 64 << 10;
const TOKEN: usize = 1 << 20;

fn reader(document: &str, syntax: Syntax) -> TurtleReader<&[u8]> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(TOKEN).unwrap(),
        prefixes: 10,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    TurtleReader::new(document.as_bytes(), syntax, RdfVersion::V12, scope, limits)
}

/// Read to the end, and tell how many items there were.
async fn read(mut reader: TurtleReader<&[u8]>) -> Result<usize, ReadError> {
    let mut items = 0;
    while reader.lend_item().await?.is_some() {
        items += 1;
    }
    Ok(items)
}

async fn limited(document: &str) -> Result<usize, ReadError> {
    read(reader(document, Syntax::Turtle).with_resolved_iri_limit(MOST)).await
}

fn assert_refused(result: Result<usize, ReadError>, what: &str) {
    match result {
        Err(error) => assert!(
            matches!(error, ReadError::TokenLimit { limit: MOST }),
            "{what}: {error}"
        ),
        Ok(items) => panic!("{what}: {items} items"),
    }
}

fn assert_base_refused(result: Result<usize, ReadError>) {
    let error = result.unwrap_err();
    assert!(
        matches!(error, ReadError::BaseLimit { limit: MOST }),
        "{error}"
    );
    assert!(
        error.to_string().len() < 100,
        "without the text of the base"
    );
}

/// An absolute IRI of 100 KiB.
fn long() -> String {
    format!("http://e.org/{}/", "x".repeat(100 << 10))
}

#[tokio::test]
async fn a_name_may_have_exactly_the_limit() {
    // What stands before and after the name, and what the namespace or the
    // base adds to it.
    for (start, end, added) in [
        ("PREFIX p: <urn:12345678>\np:", " <urn:p> 1 .", 12),
        ("PREFIX p: <urn:12345678>\np:\\~", " <urn:p> 1 .", 13),
        ("BASE <http://e.org/12/>\n<", "> <urn:p> 1 .", 16),
        ("BASE <http://e.org/12/>\n<\\u0041", "> <urn:p> 1 .", 17),
        ("BASE <http://e.org/12/>\nPREFIX p: <", ">\n", 16),
        ("BASE <http://e.org/12/>\nBASE <", ">\n", 16),
        (
            "PREFIX p: <urn:12345678>\n<urn:a> <urn:p> \"\"^^p:",
            " .",
            12,
        ),
    ] {
        let document = |bytes: usize| format!("{start}{}{end}", "x".repeat(bytes - added));
        let result = limited(&document(MOST)).await;
        assert!(result.is_ok(), "{start}: {result:?}");
        assert_refused(limited(&document(MOST + 1)).await, start);
        let unlimited = read(reader(&document(MOST + 1), Syntax::Turtle)).await;
        assert!(unlimited.is_ok(), "{start}: {unlimited:?}");
    }
}

#[tokio::test]
async fn an_iri_that_is_written_in_full_keeps_the_token_limit() {
    let long = long();
    let triple = format!("<{long}> <{long}> \"\"^^<{long}> .\n");
    // N-Triples is Turtle too, and must not depend on what reads it.
    for syntax in [Syntax::Turtle, Syntax::TriG] {
        let reader = reader(&triple, syntax).with_resolved_iri_limit(MOST);
        assert_eq!(read(reader).await.unwrap(), 1, "{syntax:?}");
    }
    // Also as a namespace or a base, and where there is a base.
    for document in [
        format!("PREFIX p: <{long}>\nBASE <{long}>\n{triple}"),
        format!("BASE <http://e.org/>\n{triple}"),
    ] {
        assert_eq!(limited(&document).await.unwrap(), 1);
    }
    assert_refused(
        limited(&format!("PREFIX p: <{long}>\np:a <urn:p> 1 .")).await,
        "a name of a long namespace",
    );
}

#[tokio::test]
async fn nothing_is_resolved_against_a_base_above_the_limit() {
    let base = format!("BASE <{}>\n", long());
    // The last two leave nearly all of the base out.
    for reference in ["a", "", "#a", "//e.org/a", "/a"] {
        for document in [
            format!("{base}<{reference}> <urn:p> 1 ."),
            format!("{base}PREFIX p: <{reference}>"),
        ] {
            assert_base_refused(limited(&document).await);
            assert!(read(reader(&document, Syntax::Turtle)).await.is_ok());
        }
    }
    // The same for a base that the caller gives.
    let given = Iri::parse_owned(long()).unwrap();
    let reader = reader("</a> <urn:p> 1 .", Syntax::Turtle)
        .with_resolved_iri_limit(MOST)
        .with_base(given)
        .unwrap();
    assert_base_refused(read(reader).await);
}

#[tokio::test]
async fn the_smaller_of_two_limits_is_named() {
    let document = format!("BASE <http://e.org/>\nPREFIX p: <{}>", "x".repeat(MOST));
    let refused = |namespaces: usize| {
        read(
            reader(&document, Syntax::Turtle)
                .with_resolved_iri_limit(MOST)
                .with_namespace_limit(namespaces),
        )
    };
    assert_refused(refused(2 * MOST).await, "a resolved namespace");
    let error = refused(1_000).await.unwrap_err();
    assert!(matches!(error, ReadError::NamespaceLimit { limit: 1_000 }));
}
