//! A blank node label holds no colon, so a name may follow it directly.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::AsyncReadExt;

async fn read(text: &str, piece: usize) -> Result<Vec<String>, ReadError> {
    let (pieces, mut sink) = tokio::io::duplex(piece);
    let source = text.as_bytes().to_vec();
    let writer = tokio::spawn(async move {
        let _ = tokio::io::AsyncWriteExt::write_all(&mut sink, &source).await;
    });
    let mut reader = TurtleReader::new(
        pieces.take(u64::MAX),
        Syntax::TriG,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(64).unwrap(),
            prefixes: 4,
        },
    );
    let mut items = Vec::new();
    let result = loop {
        match reader.next_item().await {
            Ok(Some(item)) => items.push(format!("{item:?}")),
            Ok(None) => break Ok(items),
            Err(error) => break Err(error),
        }
    };
    drop(reader);
    writer.await.unwrap();
    result
}

#[tokio::test]
async fn a_name_may_follow_a_label_directly() {
    let head = "PREFIX : <urn:x:> PREFIX b: <urn:y:>\n";
    for (tight, spaced) in [
        ("_:s:p :o .", "_:s :p :o ."),
        ("_:s:p _:o .", "_:s :p _:o ."),
        ("_:s.a:p:q _:o .", "_:s.a :p:q _:o ."),
        ("_:s: :o .", "_:s : :o ."),
        // The underscore belongs to the label.
        ("_:s_:p :o .", "_:s_ :p :o ."),
        ("_:é:p :o .", "_:é :p :o ."),
        ("_:g{_:s:p[:p :o]}", "_:g { _:s :p [ :p :o ] }"),
        ("<<_:s:p _:o>>:q 1 .", "<< _:s :p _:o >> :q 1 ."),
    ] {
        let expected = read(&format!("{head}{spaced}"), 4096).await.unwrap();
        for piece in [1, 2, 3, 7, 4096] {
            let actual = read(&format!("{head}{tight}"), piece).await;
            assert_eq!(actual.unwrap(), expected, "{tight} in pieces of {piece}");
        }
    }
}

#[tokio::test]
async fn other_bytes_after_a_label_are_still_refused() {
    for text in [
        "_:s%20 <urn:p> 1 .",
        "_:s\\:p <urn:p> 1 .",
        "_::p <urn:p> 1 .",
    ] {
        assert!(read(text, 4096).await.is_err(), "{text}");
    }
    let long = format!("PREFIX : <urn:x:> _:{}:p 1 .", "s".repeat(65));
    assert!(matches!(
        read(&long, 4096).await,
        Err(ReadError::TokenLimit { .. })
    ));
}

/// Where a read ends, also inside a character, changes nothing.
#[tokio::test]
async fn names_may_arrive_in_any_pieces() {
    let text = "PREFIX é: <urn:x:> PREFIX aé.é: <urn:y:>\n\
                _:é é:é aé.é:日本 , é:a%41 , é:a\\~é , é:𐀀 . _:a日.本 é:é _:𐀀 .";
    let expected = read(text, 4096).await.unwrap();
    assert_eq!(expected.len(), 5);
    for piece in 1..=9 {
        assert_eq!(read(text, piece).await.unwrap(), expected, "{piece}");
    }
}
