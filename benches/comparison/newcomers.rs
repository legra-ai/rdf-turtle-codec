//! Readers added from the 2026-12-18 competitor survey: oxixml-turtle,
//! the rdf-reader-turtle / rdf-reader-trig async readers, purrdf-rdf and
//! turtle-syntax-next.

use std::io::Cursor;

use futures_util::StreamExt;
use rdf_reader_trig::TrigReader;
use rdf_reader_turtle::TurtleReader;
use turtle_syntax_next::{Document, Parse};

use crate::subjects::Format;

/// oxixml-turtle 0.1, an oxttl API clone over its own model.
pub struct Oxixml;

impl Oxixml {
    pub fn read(format: Format, text: &str) -> usize {
        match format {
            Format::Turtle => oxixml_turtle::TurtleParser::new()
                .for_slice(text)
                .inspect(|triple| assert!(triple.is_ok(), "oxixml-turtle reads"))
                .count(),
            Format::TriG => oxixml_turtle::TriGParser::new()
                .for_slice(text)
                .inspect(|quad| assert!(quad.is_ok(), "oxixml-turtle reads"))
                .count(),
        }
    }
}

/// rdf-reader-turtle / rdf-reader-trig 0.5 (RDF.rs), async streams.
pub struct RdfReader;

impl RdfReader {
    pub fn read(format: Format, text: &str) -> usize {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let input = Cursor::new(text.as_bytes().to_vec());
        runtime.block_on(async {
            match format {
                Format::Turtle => {
                    TurtleReader::from(input)
                        .into_stream()
                        .inspect(|item| assert!(item.is_ok(), "rdf-reader-turtle reads"))
                        .count()
                        .await
                }
                Format::TriG => {
                    TrigReader::from(input)
                        .into_stream()
                        .inspect(|item| assert!(item.is_ok(), "rdf-reader-trig reads"))
                        .count()
                        .await
                }
            }
        })
    }
}

/// purrdf-rdf 5.1: parses into a resident dataset.
pub struct Purrdf;

impl Purrdf {
    pub fn read(format: Format, text: &str) -> usize {
        let media_type = match format {
            Format::Turtle => "text/turtle",
            Format::TriG => "application/trig",
        };
        let dataset = purrdf_rdf::parse_dataset(text.as_bytes(), media_type, None)
            .expect("purrdf-rdf reads");
        purrdf_rdf::flat_rdf_quads(&dataset).count()
    }
}

/// turtle-syntax-next 7.0, the maintained fork of turtle-syntax: a Turtle
/// reader building a whole document.
pub struct TurtleSyntaxNext;

impl TurtleSyntaxNext {
    const RDF_LIST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#List";

    pub fn read(text: &str) -> usize {
        Document::parse_str(text, |span| span)
            .expect("turtle-syntax-next reads")
            .0
            .build_lexical_triples(None, rdf_types_next::generator::Blank::new())
            .expect("turtle-syntax-next builds")
            .iter()
            .filter(|triple| {
                !matches!(
                    &triple.2,
                    rdf_types_next::Term::Id(rdf_types_next::Id::Iri(iri))
                        if iri.as_str() == Self::RDF_LIST
                )
            })
            .count()
    }
}
