# rdf-turtle-codec

Rust Turtle and TriG codec under development.

`TurtleWriter` writes shared RDF triples as Turtle and shared dataset items
as TriG. Each call buffers one bounded statement or graph declaration, then
awaits the Tokio sink. TriG can express empty named graphs and interleaved
graph labels. Blank node labels are encoded within one caller-supplied scope.
An interrupted output write stops the writer and may leave a partial item.

The writer supports RDF 1.1 and RDF 1.2 terms, including RDF 1.2 directional
literals and bounded triple terms. It announces RDF 1.2 on the first item
when selected. Compact prefix rendering and the streaming readers are future
implementation slices. The focused tests do not establish full conformance.

## Standards and conformance targets

Read and write [Turtle 1.1](https://www.w3.org/TR/turtle/), [TriG 1.1](https://www.w3.org/TR/trig/), [Turtle 1.2](https://www.w3.org/TR/rdf12-turtle/) and [TriG 1.2](https://www.w3.org/TR/rdf12-trig/).

The shared RDF stack targets full [RDF 1.1](https://www.w3.org/TR/rdf11-concepts/) and
[RDF 1.2](https://www.w3.org/TR/rdf12-concepts/) support. Each RDF codec will
track applicable syntax, processing and round-trip evidence separately by
revision. Use pinned specification snapshots and official test suites, and
record draft revisions and unsupported cases explicitly. OWL codecs and
validators follow their OWL 2 specifications. The mapper owns conversion
between OWL structural values and RDF graphs.

These are implementation targets. Conformance will be reported with test evidence.

## Related projects

- [rdf-line-codec](https://github.com/legra-ai/rdf-line-codec)
- [rdf-xml-codec](https://github.com/legra-ai/rdf-xml-codec)
- [rdf-jsonld-codec](https://github.com/legra-ai/rdf-jsonld-codec)
- [rdf-rdfa-codec](https://github.com/legra-ai/rdf-rdfa-codec)
- [owl-functional-codec](https://github.com/legra-ai/owl-functional-codec)
- [owl-xml-codec](https://github.com/legra-ai/owl-xml-codec)
- [owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)
- [owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)
- [owl-profile-validator](https://github.com/legra-ai/owl-profile-validator)

See the [OWL ecosystem map](https://github.com/legra-ai/owl-structural-model/blob/main/ECOSYSTEM.md).
