//! Number and Boolean shorthand reads back as the identical literal.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use oxttl::TriGParser;
use rdf_structural_model::{DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{
    LiteralStyle, RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriterLimits,
};

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const DATATYPES: [&str; 4] = ["integer", "decimal", "double", "boolean"];

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn quad(lexical: &str, datatype: &str, graph: GraphName) -> Quad {
    let literal = Literal::typed(lexical, iri(&format!("{XSD}{datatype}"))).unwrap();
    let triple = Triple::new(
        Subject::Iri(iri("urn:s")),
        iri("urn:p"),
        Term::Literal(literal),
    );
    Quad::new(triple, graph)
}

async fn write(quads: &[Quad], style: LiteralStyle) -> String {
    let limits = WriterLimits {
        item_bytes: NonZeroUsize::new(256).unwrap(),
        prefixes: 0,
    };
    let mut writer =
        TurtleWriter::with_limits(Vec::new(), iri("urn:scope"), RdfVersion::V11, limits)
            .with_literal_style(style);
    for quad in quads {
        writer.write_dataset_item(quad).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

async fn read(text: &str) -> Vec<Quad> {
    let limits = ReadLimits {
        token_bytes: NonZeroUsize::new(256).unwrap(),
        prefixes: 0,
    };
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::TriG,
        RdfVersion::V11,
        iri("urn:scope"),
        limits,
    );
    let mut quads = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if let DatasetItem::Quad(quad) = item {
            quads.push(quad);
        }
    }
    quads
}

/// Our reader and oxttl, an independent one, both give back every literal.
async fn assert_round_trip(quads: &[Quad]) {
    let text = write(quads, LiteralStyle::Shorthand).await;
    assert!(read(&text).await == quads, "our reader");
    let parsed: Vec<_> = TriGParser::new()
        .for_slice(&text)
        .map(|quad| quad.unwrap().object)
        .collect();
    assert_eq!(parsed.len(), quads.len());
    for (parsed, quad) in parsed.iter().zip(quads) {
        let (oxrdf::Term::Literal(parsed), Term::Literal(literal)) =
            (parsed, quad.triple().object())
        else {
            panic!("expected literals");
        };
        assert_eq!(parsed.value(), literal.lexical());
        assert_eq!(
            parsed.datatype().as_str(),
            literal.metadata().datatype().as_str()
        );
    }
}

#[tokio::test]
async fn every_short_numeric_spelling_round_trips() {
    const ALPHABET: &[u8] = b"+-.eE01";
    let mut lexicals = vec![String::new()];
    let mut from = 0;
    for _ in 0..5 {
        let to = lexicals.len();
        for at in from..to {
            for &byte in ALPHABET {
                lexicals.push(format!("{}{}", lexicals[at], char::from(byte)));
            }
        }
        from = to;
    }
    for datatype in DATATYPES {
        let quads: Vec<_> = lexicals
            .iter()
            .map(|lexical| quad(lexical, datatype, GraphName::Default))
            .collect();
        assert_round_trip(&quads).await;
    }
}

#[tokio::test]
async fn only_exact_tokens_of_the_datatype_are_bare() {
    let cases = [
        ("integer", "1", true),
        ("integer", "01", true),
        ("integer", "+1", true),
        ("integer", "-0", true),
        ("integer", "", false),
        ("integer", "-", false),
        ("integer", " 1", false),
        ("integer", "1 ", false),
        ("integer", "1.0", false),
        ("integer", "1e0", false),
        ("integer", "\u{661}", false),
        ("decimal", "1.0", true),
        ("decimal", ".5", true),
        ("decimal", "-.5", true),
        ("decimal", "1.", false),
        ("decimal", ".", false),
        ("decimal", "1", false),
        ("decimal", "1.0e0", false),
        ("double", "1e0", true),
        ("double", "1.E+0", true),
        ("double", ".5e-1", true),
        ("double", ".e0", false),
        ("double", "1e", false),
        ("double", "1.5", false),
        ("double", "1", false),
        ("double", "INF", false),
        ("double", "-INF", false),
        ("double", "NaN", false),
        ("boolean", "true", true),
        ("boolean", "false", true),
        ("boolean", "TRUE", false),
        ("boolean", "1", false),
        ("long", "1", false),
        ("float", "1e0", false),
        ("string", "true", false),
    ];
    for (datatype, lexical, bare) in cases {
        let quads = [quad(lexical, datatype, GraphName::Default)];
        let text = write(&quads, LiteralStyle::Shorthand).await;
        let expected = match (bare, datatype) {
            (true, _) => format!("<urn:s> <urn:p> {lexical} .\n"),
            (false, "string") => format!("<urn:s> <urn:p> \"{lexical}\" .\n"),
            (false, _) => format!("<urn:s> <urn:p> \"{lexical}\"^^<{XSD}{datatype}> .\n"),
        };
        assert_eq!(text, expected);
        assert_round_trip(&quads).await;
    }
}

#[tokio::test]
async fn bare_tokens_are_safe_before_every_separator() {
    let graph = || GraphName::Iri(iri("urn:g"));
    let quads = [
        quad("1", "integer", GraphName::Default),
        quad("2", "integer", GraphName::Default),
        quad("3", "integer", graph()),
        quad("4.5", "decimal", graph()),
        quad("1e0", "double", graph()),
        quad("true", "boolean", graph()),
    ];
    let text = write(&quads, LiteralStyle::Shorthand).await;
    assert_eq!(
        text,
        "<urn:s> <urn:p> 1 , 2 .\nGRAPH <urn:g> { <urn:s> <urn:p> 3 , 4.5 , 1e0 , true . }\n"
    );
    assert_round_trip(&quads).await;
}

#[tokio::test]
async fn the_quoted_style_spells_every_datatype_out() {
    let quads = [quad("1", "integer", GraphName::Default)];
    assert_eq!(
        write(&quads, LiteralStyle::Quoted).await,
        format!("<urn:s> <urn:p> \"1\"^^<{XSD}integer> .\n")
    );
}
