//! What an error says was expected where a term of the wrong kind stands.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

async fn failure(text: &str) -> ReadError {
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::TriG,
        RdfVersion::V12,
        Iri::parse_owned("urn:scope".to_owned()).unwrap(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(256).unwrap(),
            prefixes: 4,
        },
    );
    loop {
        match reader.lend_item().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("{text} was read"),
            Err(error) => return error,
        }
    }
}

#[tokio::test]
async fn the_message_names_the_position() {
    for (texts, expected) in [
        (
            &[
                ". ",
                "\"s\" <urn:p> 1 .",
                "1 <urn:p> 1 .",
                "a <urn:p> 1 .",
                "<<( <urn:s> <urn:p> 1 )>> <urn:p> 1 .",
                "<urn:s> <urn:p> <<( 1 <urn:p> 1 )>> .",
                "<< \"s\" <urn:p> 1 >> .",
            ][..],
            "expected a subject",
        ),
        (
            &[
                "<urn:s> .",
                "<urn:s> 1 2 .",
                "<urn:s> \"p\" 2 .",
                "<urn:s> _:p 2 .",
                "<urn:s> is 2 .",
                "[ 1 2 ] .",
                "<urn:s> <urn:p> <<( <urn:s> _:p 1 )>> .",
            ],
            "expected a predicate",
        ),
        (
            &[
                "<urn:s> <urn:p> .",
                "<urn:s> <urn:p> ; <urn:q> 1 .",
                "<urn:s> <urn:p> 1 , .",
                "<urn:s> <urn:p> word .",
                "<urn:s> <urn:p>",
                "<urn:s> <urn:p> [ <urn:q> ] .",
                "<urn:s> <urn:p> <<( <urn:s> <urn:p> )>> .",
            ],
            "expected an object",
        ),
        (&["GRAPH 1 { }", "GRAPH { }"], "expected a graph name"),
        (
            &[
                "<urn:s> <urn:p> 1 ~ word .",
                "<< <urn:s> <urn:p> 1 ~ 2 >> .",
            ],
            "expected a reifier",
        ),
        (
            &["<urn:s> <urn:p> \"1\"^^_:d .", "<urn:s> <urn:p> \"1\"^^ ."],
            "expected a datatype",
        ),
    ] {
        for text in texts {
            assert_eq!(failure(text).await.to_string(), expected, "{text}");
        }
    }
}
