use oxrdf::{GraphName, Quad as OxQuad, TripleRef};
use oxttl::{TriGParser, TriGSerializer, TurtleParser, TurtleSerializer};
use sophia_api::{
    prelude::{QuadSerializer, QuadSource, TripleSerializer, TripleSource},
    quad::Spog,
    term::SimpleTerm,
};
use sophia_turtle::{
    parser::{trig, turtle},
    serializer::{trig::TriGSerializer as SophiaTriG, turtle::TurtleSerializer as SophiaTurtle},
};
use turtle_syntax::{Document, Parse};

use crate::subjects::{Format, Sink};

/// oxttl 0.2, the maintained successor of rio_turtle.
pub struct Oxttl;

impl Oxttl {
    const PREFIXES: [(&str, &str); 3] = [
        ("ex", "http://example.org/vocab#"),
        ("res", "http://example.org/resource/"),
        ("xsd", "http://www.w3.org/2001/XMLSchema#"),
    ];

    pub fn read(format: Format, text: &str) -> usize {
        match format {
            Format::Turtle => TurtleParser::new()
                .for_slice(text)
                .inspect(|triple| assert!(triple.is_ok(), "oxttl reads"))
                .count(),
            Format::TriG => TriGParser::new()
                .for_slice(text)
                .inspect(|quad| assert!(quad.is_ok(), "oxttl reads"))
                .count(),
        }
    }

    pub fn quads(format: Format, text: &str) -> Vec<OxQuad> {
        match format {
            Format::Turtle => TurtleParser::new()
                .for_slice(text)
                .map(|triple| triple.map(|triple| triple.in_graph(GraphName::DefaultGraph)))
                .collect::<Result<_, _>>(),
            Format::TriG => TriGParser::new().for_slice(text).collect::<Result<_, _>>(),
        }
        .expect("oxttl reads")
    }

    pub fn write<W: Sink>(format: Format, quads: &[OxQuad], sink: W) -> W {
        match format {
            Format::Turtle => {
                let mut serializer = TurtleSerializer::new();
                for (label, namespace) in Self::PREFIXES {
                    serializer = serializer
                        .with_prefix(label, namespace)
                        .expect("valid prefix");
                }
                let mut writer = serializer.for_writer(sink);
                for quad in quads {
                    let triple = TripleRef::new(&quad.subject, &quad.predicate, &quad.object);
                    writer.serialize_triple(triple).expect("oxttl writes");
                }
                writer.finish().expect("oxttl finishes")
            }
            Format::TriG => {
                let mut serializer = TriGSerializer::new();
                for (label, namespace) in Self::PREFIXES {
                    serializer = serializer
                        .with_prefix(label, namespace)
                        .expect("valid prefix");
                }
                let mut writer = serializer.for_writer(sink);
                for quad in quads {
                    writer.serialize_quad(quad).expect("oxttl writes");
                }
                writer.finish().expect("oxttl finishes")
            }
        }
    }
}

/// sophia_turtle 0.10, in its default streaming serializer mode.
pub struct Sophia;

impl Sophia {
    pub fn read(format: Format, text: &str) -> usize {
        let mut count = 0;
        match format {
            Format::Turtle => turtle::parse_str(text).for_each_triple(|_| count += 1),
            Format::TriG => trig::parse_str(text).for_each_quad(|_| count += 1),
        }
        .expect("sophia reads");
        count
    }

    pub fn triples(text: &str) -> Vec<[SimpleTerm<'static>; 3]> {
        turtle::parse_str(text)
            .collect_triples()
            .expect("sophia reads")
    }

    pub fn quads(text: &str) -> Vec<Spog<SimpleTerm<'static>>> {
        trig::parse_str(text).collect_quads().expect("sophia reads")
    }

    pub fn write_triples<W: Sink>(triples: &[[SimpleTerm<'static>; 3]], mut sink: W) -> W {
        SophiaTurtle::new(&mut sink)
            .serialize_graph(&triples)
            .map(|_| ())
            .expect("sophia writes");
        sink
    }

    pub fn write_quads<W: Sink>(quads: &[Spog<SimpleTerm<'static>>], mut sink: W) -> W {
        SophiaTriG::new(&mut sink)
            .serialize_dataset(&quads)
            .map(|_| ())
            .expect("sophia writes");
        sink
    }
}

/// turtle-syntax 6 (rdf-types family): parses a whole document to a syntax
/// tree, then builds its triples. It also types every collection node as
/// `rdf:List`, which Turtle does not produce; those triples are not counted.
pub struct TurtleSyntax;

impl TurtleSyntax {
    const RDF_LIST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#List";

    pub fn read(text: &str) -> usize {
        Document::parse_str(text, |span| span)
            .expect("turtle-syntax reads")
            .build_triples(None, rdf_types::generator::Blank::new())
            .expect("turtle-syntax builds")
            .iter()
            .filter(|triple| {
                !matches!(
                    &triple.0.2.0,
                    rdf_types::Term::Id(rdf_types::Id::Iri(iri)) if iri.as_str() == Self::RDF_LIST
                )
            })
            .count()
    }
}
