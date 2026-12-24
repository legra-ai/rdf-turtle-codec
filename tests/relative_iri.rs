//! A relative IRI reference where no base is in force.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{DocumentPosition, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

const TOKEN_BYTES: usize = 64;

fn reader(text: &str, syntax: Syntax) -> TurtleReader<&[u8]> {
    TurtleReader::new(
        text.as_bytes(),
        syntax,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(TOKEN_BYTES).unwrap(),
            prefixes: 4,
        },
    )
}

/// Reads to the end or the first error.
async fn read(reader: &mut TurtleReader<&[u8]>) -> Result<(), ReadError> {
    while reader.next_item().await?.is_some() {}
    Ok(())
}

/// Checks that reading fails on `reference`, whose `<` stands at `§`, and
/// that a base is all that is missing.
async fn lacks_a_base(marked: &str, reference: &str, syntax: Syntax) {
    let (before, after) = marked.split_once('§').expect("a mark");
    let text = format!("{before}{after}");
    let mut without = reader(&text, syntax);
    match read(&mut without).await {
        Err(ReadError::RelativeIri { reference: found }) => assert_eq!(&*found, reference),
        other => panic!("{other:?} in {text}"),
    }
    assert_eq!(
        without.error_position(),
        Some(DocumentPosition::START.after(before.as_bytes())),
        "{text}"
    );
    let base = Iri::parse_owned("http://example.org/".to_owned()).unwrap();
    let mut with = reader(&text, syntax).with_base(base).unwrap();
    read(&mut with).await.unwrap();
}

#[tokio::test]
async fn every_place_of_an_iri_reports_the_reference() {
    for (marked, reference) in [
        ("§<rel> <urn:p> 1 .", "rel"),
        ("<urn:s>\n §<#p> 1 .", "#p"),
        ("<urn:s> <urn:p> 1 ,\n§<../o?q> .", "../o?q"),
        ("<urn:s> <urn:p> §<> .", ""),
        ("<urn:s> <urn:p> §<//host/é> .", "//host/é"),
        ("@base §<dir/> .\n<s> <p> 1 .", "dir/"),
        ("BASE §<dir/>\n<s> <p> 1 .", "dir/"),
        ("@prefix ex: §<ns#> .\nex:s ex:p 1 .", "ns#"),
        ("PREFIX ex: §<ns#>\nex:s ex:p 1 .", "ns#"),
        ("<urn:s> <urn:p> \"1\"^^§<int> .", "int"),
        ("<urn:s> <urn:p> [ <urn:q> ( §<rel> ) ] .", "rel"),
        ("<urn:s> <urn:p> <<( <urn:s> <urn:p> §<rel> )>> .", "rel"),
    ] {
        for syntax in [Syntax::Turtle, Syntax::TriG] {
            lacks_a_base(marked, reference, syntax).await;
        }
    }
    for (marked, reference) in [
        ("§<g> { <urn:s> <urn:p> 1 . }", "g"),
        ("GRAPH §<g> { <urn:s> <urn:p> 1 . }", "g"),
        ("<urn:g> { <urn:s> <urn:p> §<o> . }", "o"),
    ] {
        lacks_a_base(marked, reference, Syntax::TriG).await;
    }
}

#[tokio::test]
async fn the_reference_is_the_text_of_the_document() {
    lacks_a_base("<urn:s> <urn:p> §<\\u0061b> .", "\\u0061b", Syntax::Turtle).await;
}

#[tokio::test]
async fn the_token_limit_bounds_the_reference() {
    let longest = "x".repeat(TOKEN_BYTES);
    for length in 1..=2 * TOKEN_BYTES {
        let text = format!("<urn:s> <urn:p> <{}> .", "x".repeat(length));
        match read(&mut reader(&text, Syntax::Turtle)).await {
            Err(ReadError::RelativeIri { reference }) => {
                assert!(longest.starts_with(&*reference), "{length}");
            }
            Err(ReadError::TokenLimit { limit }) => {
                assert!(limit == TOKEN_BYTES && length + 2 > TOKEN_BYTES, "{length}");
            }
            other => panic!("{other:?} for {length} bytes"),
        }
    }
}

#[test]
fn the_error_stays_as_large_as_its_largest_other_variant() {
    assert!(size_of::<ReadError>() <= size_of::<iri_namespace::ExpansionError>() + 8);
}
