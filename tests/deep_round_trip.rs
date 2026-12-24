//! The deepest triple terms go through N-Triples, Turtle and RDF/XML and come
//! back unchanged, on a thread with half of a 2 MiB stack.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_line_codec::{LineEncoder, LineReader, LineSyntax, RdfVersion as LineVersion};
use rdf_structural_model::{DatasetItem, Triple};
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter};
use rdf_xml_codec::{Config, RdfXmlReader, Writer};

const LEVELS: usize = TurtleReader::<&[u8]>::MAX_TRIPLE_NESTING;
const BYTES: NonZeroUsize = NonZeroUsize::new(1 << 20).unwrap();

/// Half the 2 MiB a spawned thread has, to leave the caller room.
const STACK: usize = 1 << 20;

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:scope".to_owned()).unwrap()
}

fn line(levels: usize) -> String {
    let (open, close) = ("<<( <urn:s> <urn:p> ", " )>>");
    let object = "\"é\"^^<urn:d>";
    let term = format!("{}{object}{}", open.repeat(levels), close.repeat(levels));
    format!("<urn:s> <urn:p> {term} .\n")
}

fn to_line(triple: &Triple) -> String {
    let mut text = Vec::new();
    LineEncoder::new(LineVersion::V12, BYTES, LEVELS)
        .encode_ntriple(triple, &mut text)
        .unwrap();
    String::from_utf8(text).unwrap()
}

async fn line_to_turtle(text: &str) -> Vec<u8> {
    let syntax = LineSyntax::new(scope(), LineVersion::V12, LEVELS);
    let mut lines = LineReader::new(text.as_bytes(), BYTES, syntax);
    let mut writer = TurtleWriter::new(Vec::new(), scope(), RdfVersion::V12, BYTES)
        .with_triple_nesting_limit(LEVELS);
    while let Some(triple) = lines.next_ntriple().await.unwrap() {
        writer.write_triple(&triple).await.unwrap();
    }
    writer.finish().await.unwrap()
}

async fn from_turtle(text: &[u8]) -> Triple {
    let limits = ReadLimits {
        token_bytes: BYTES,
        prefixes: 4,
    };
    let mut reader = TurtleReader::new(text, Syntax::Turtle, RdfVersion::V12, scope(), limits)
        .with_triple_nesting_limit(LEVELS);
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("a statement")
    };
    assert!(reader.next_item().await.unwrap().is_none());
    quad.into_parts().0
}

async fn through_xml(triple: &Triple) -> Triple {
    let mut writer = Writer::new_rdf12(Vec::new(), BYTES).with_nesting_limit(LEVELS);
    writer.write(triple).await.unwrap();
    let text = writer.finish().await.unwrap();
    let config =
        Config::without_base(scope(), BYTES).with_max_depth(NonZeroUsize::new(4 * LEVELS).unwrap());
    let mut reader = RdfXmlReader::new(&text[..], config);
    let triple = reader.next_triple().await.unwrap().unwrap();
    assert!(reader.next_triple().await.unwrap().is_none());
    triple
}

async fn to_turtle(triple: &Triple) -> Vec<u8> {
    let mut writer = TurtleWriter::new(Vec::new(), scope(), RdfVersion::V12, BYTES)
        .with_triple_nesting_limit(LEVELS);
    writer.write_triple(triple).await.unwrap();
    writer.finish().await.unwrap()
}

#[test]
fn the_deepest_terms_survive_every_syntax() {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(async {
                    for levels in [1, 32, 33, LEVELS] {
                        let text = line(levels);
                        let turtle = line_to_turtle(&text).await;
                        let read = from_turtle(&turtle).await;
                        assert_eq!(to_line(&read), text);
                        let from_xml = through_xml(&read).await;
                        assert!(from_xml == read, "{levels}");
                        let again = from_turtle(&to_turtle(&from_xml).await).await;
                        assert_eq!(to_line(&again), text);
                    }
                });
        })
        .unwrap()
        .join()
        .unwrap();
}
