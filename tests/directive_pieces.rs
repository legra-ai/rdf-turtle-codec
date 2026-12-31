//! A directive counts from its last token on, wherever the pieces of a
//! document end.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

#[path = "pieces/source.rs"]
mod source;

use source::Pieces;

fn reader(pieces: Vec<&[u8]>) -> TurtleReader<Pieces<'_>> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(1 << 16).unwrap(),
        prefixes: 100,
    };
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    TurtleReader::new(
        Pieces::new(pieces),
        Syntax::TriG,
        RdfVersion::V12,
        scope,
        limits,
    )
}

/// The items as text, and the error if there is one.
async fn read(reader: &mut TurtleReader<Pieces<'_>>) -> (Vec<String>, Option<ReadError>) {
    let mut items = Vec::new();
    loop {
        match reader.next_item().await {
            Ok(Some(item)) => items.push(format!("{item:?}")),
            Ok(None) => return (items, None),
            Err(error) => return (items, Some(error)),
        }
    }
}

fn prefixes(reader: &TurtleReader<Pieces<'_>>) -> Vec<(String, String)> {
    reader
        .prefixes()
        .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
        .collect()
}

const DOCUMENT: &str = "@prefix a: <urn:one#> . a:s a:p a:o .
    PREFIX a: <urn:two#> a:s a:p a:o , [ a:q ( 1 a:r ) ] .
    @base <http://b.org/x/> . <s> a:p <o> . BASE <y/> <s> a:p <<( <s> a:p <o> )>> .
    @prefix a: <z#> . @prefix b: <#b> . a:s b:p a:o {| a:q b:r |} . a:g { a:s a:p b:o }
    VERSION \"1.2\" @version \"1.2\" . <s> a:p 1.5 .";

#[tokio::test]
async fn statements_after_a_directive_see_it_wherever_a_piece_ends() {
    let bytes = DOCUMENT.as_bytes();
    let mut whole = reader(vec![bytes]);
    let (items, error) = read(&mut whole).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(items.len(), 16, "{items:#?}");
    let declared = prefixes(&whole);
    let every = |size| bytes.chunks(size).collect::<Vec<_>>();
    let halves = (0..bytes.len()).map(|at| vec![&bytes[..at], &bytes[at..]]);
    for pieces in halves.chain((1..20).map(every)) {
        let sizes: Vec<_> = pieces.iter().map(|piece| piece.len()).take(2).collect();
        let pieces = pieces
            .into_iter()
            .filter(|piece| !piece.is_empty())
            .collect();
        let mut reader = reader(pieces);
        let (found, error) = read(&mut reader).await;
        assert!(error.is_none(), "{sizes:?}: {error:?}");
        assert_eq!(found, items, "{sizes:?}");
        assert_eq!(prefixes(&reader), declared, "{sizes:?}");
    }
}

/// A directive that ends too early leaves the prefixes as they were.
#[tokio::test]
async fn half_a_directive_changes_nothing() {
    let start = "PREFIX a: <urn:one#>\n";
    for directive in [
        "@prefix a: <urn:two#> .",
        "@prefix b: <urn:two#> .",
        "@base <urn:b> .",
    ] {
        for end in 1..directive.len() {
            let document = format!("{start}{}", &directive[..end]);
            for size in [1, usize::MAX] {
                let mut reader = reader(document.as_bytes().chunks(size).collect());
                let (_, error) = read(&mut reader).await;
                assert!(error.is_some(), "{document}");
                assert_eq!(
                    prefixes(&reader),
                    [("a".to_owned(), "urn:one#".to_owned())],
                    "{document}"
                );
            }
        }
    }
}
