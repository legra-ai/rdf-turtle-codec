use oxrdf::{
    GraphName as OxGraphName, Literal as OxLiteral, NamedOrBlankNode, Quad as OxQuad,
    Term as OxTerm, vocab::xsd,
};
use rio_api::{
    formatter::{QuadsFormatter, TriplesFormatter},
    model::{BlankNode, GraphName, Literal, NamedNode, Quad, Subject, Term, Triple},
    parser::{QuadsParser, TriplesParser},
};
use rio_turtle::{TriGFormatter, TriGParser, TurtleError, TurtleFormatter, TurtleParser};

use crate::subjects::{Format, Sink};

/// rio_turtle 0.8, which writes without prefixes. Its model borrows, so the writer starts from owned oxrdf
/// statements and borrows them without allocating.
pub struct Rio;

impl Rio {
    pub fn read(format: Format, text: &str) -> usize {
        let mut count = 0;
        match format {
            Format::Turtle => TurtleParser::new(text.as_bytes(), None).parse_all(&mut |_| {
                count += 1;
                Ok::<_, TurtleError>(())
            }),
            Format::TriG => TriGParser::new(text.as_bytes(), None).parse_all(&mut |_| {
                count += 1;
                Ok::<_, TurtleError>(())
            }),
        }
        .expect("rio reads");
        count
    }

    pub fn write<W: Sink>(format: Format, quads: &[OxQuad], sink: W) -> W {
        match format {
            Format::Turtle => {
                let mut formatter = TurtleFormatter::new(sink);
                for quad in quads {
                    formatter.format(&Self::triple(quad)).expect("rio writes");
                }
                formatter.finish().expect("rio finishes")
            }
            Format::TriG => {
                let mut formatter = TriGFormatter::new(sink);
                for quad in quads {
                    formatter.format(&Self::quad(quad)).expect("rio writes");
                }
                formatter.finish().expect("rio finishes")
            }
        }
    }

    fn quad(quad: &OxQuad) -> Quad<'_> {
        Quad {
            subject: Self::subject(&quad.subject),
            predicate: NamedNode {
                iri: quad.predicate.as_str(),
            },
            object: Self::term(&quad.object),
            graph_name: match &quad.graph_name {
                OxGraphName::NamedNode(node) => {
                    Some(GraphName::NamedNode(NamedNode { iri: node.as_str() }))
                }
                OxGraphName::BlankNode(node) => {
                    Some(GraphName::BlankNode(BlankNode { id: node.as_str() }))
                }
                OxGraphName::DefaultGraph => None,
            },
        }
    }

    fn triple(quad: &OxQuad) -> Triple<'_> {
        Triple {
            subject: Self::subject(&quad.subject),
            predicate: NamedNode {
                iri: quad.predicate.as_str(),
            },
            object: Self::term(&quad.object),
        }
    }

    fn subject(subject: &NamedOrBlankNode) -> Subject<'_> {
        match subject {
            NamedOrBlankNode::NamedNode(node) => {
                Subject::NamedNode(NamedNode { iri: node.as_str() })
            }
            NamedOrBlankNode::BlankNode(node) => {
                Subject::BlankNode(BlankNode { id: node.as_str() })
            }
        }
    }

    fn term(term: &OxTerm) -> Term<'_> {
        match term {
            OxTerm::NamedNode(node) => Term::NamedNode(NamedNode { iri: node.as_str() }),
            OxTerm::BlankNode(node) => Term::BlankNode(BlankNode { id: node.as_str() }),
            OxTerm::Literal(literal) => Term::Literal(Self::literal(literal)),
            // oxrdf's `rdf-12` feature (enabled by other dev-dependencies) adds
            // triple terms; the generated corpus has none.
            #[allow(unreachable_patterns)]
            _ => unreachable!("the benchmark corpus has no triple terms"),
        }
    }

    fn literal(literal: &OxLiteral) -> Literal<'_> {
        if let Some(language) = literal.language() {
            Literal::LanguageTaggedString {
                value: literal.value(),
                language,
            }
        } else if literal.datatype() == xsd::STRING {
            Literal::Simple {
                value: literal.value(),
            }
        } else {
            Literal::Typed {
                value: literal.value(),
                datatype: NamedNode {
                    iri: literal.datatype().as_str(),
                },
            }
        }
    }
}
