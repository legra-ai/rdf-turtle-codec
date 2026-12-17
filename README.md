# rdf-turtle-codec

Rust Turtle and TriG codec under development.

`TurtleWriter` writes shared RDF triples as Turtle and shared dataset items
as TriG. Each call buffers one bounded statement or graph declaration, then
awaits the Tokio sink. Statements keep their input order: one that repeats
the subject (and predicate) of the statement before it continues it as a
predicate (or object) list, consecutive statements of one named graph share
a graph block, and `rdf:type` is written as `a`. The last statement stays
open until the next item or `finish`. TriG can express empty named graphs and interleaved
graph labels. A blank node of the writer's scope is written as `_:b` plus its hex
label; a node of any other scope as `_:b` plus its hex scope, `_` and its hex label,
so blank nodes of different scopes stay distinct in one document.
An interrupted output write stops the writer and may leave a partial item.

The writer supports RDF 1.1 and RDF 1.2 terms, including RDF 1.2 directional
literals and bounded triple terms. It announces RDF 1.2 on the first item
when selected. Create a writer with `WriterLimits` to enable bounded prefix
bindings. `write_prefix` emits each declaration before using its binding.
Prefix bindings, prefixed-name expansion, base resolution and IRI
abbreviation use [iri-namespace](https://crates.io/crates/iri-namespace).
The writer picks the longest matching namespace, escapes `PN_LOCAL`
punctuation in the local name, and emits a full IRI when no namespace
matches or the local name cannot be written. Rebinding a label affects
later items only.

`TurtleReader` pulls individual shared dataset items from a Tokio source.
The reader supports base and prefix directives, IRI names, labelled and anonymous blank nodes,
short and triple-quoted string literals, numeric and Boolean shorthand, and predicate/object
lists. Numeric shorthand retains its original lexical spelling and uses the
corresponding XSD datatype. The lexer distinguishes number characters from
adjacent list members, statement periods, and prefixed names without reading
an entire following token. TriG preserves named graph
identity and empty declarations. RDF 1.2 mode also accepts matching version
directives and directional string literals. At-sign directives and language
suffixes stop at their grammar boundaries, including when a default-prefix name
follows immediately. Caller limits bound tokens,
resolved IRIs and the retained prefix count. Input read-ahead is 1 KiB; tokens that lie inside it are scanned in place, and the
reader keeps one current subject and predicate while streaming a list.
Blank-node property lists and collections work in subject and object
positions. Empty collections use `rdf:nil`. Nonempty collections emit
`rdf:first` and `rdf:rest` triples as their members arrive, with no buffering
of the full list. RDF 1.2 triple terms remain quoted objects, including
when nested. Property lists, collections and triple terms share a 32-level
nesting limit. List triples are emitted before the enclosing triple. Parse
failures and cancelled reads stop the reader. A complete document
requires reading to successful EOF.

`TurtleReader::lend_item` is the fast path: it lends each item as borrowed
`&str` model values, valid until the next pull. The terms the reader holds
across items (a subject through its predicate list, a predicate through its
object list, open property lists and collections) live in reference-counted
slots whose text buffers return to a small pool when released, and the lexer
fills tokens from that pool, so reading allocates nothing per term once the
buffers are warm. Prefixed names expand with `Iri::with_suffix_in`, which
validates only the suffix; IRIs sharing a recent scheme and authority are
validated from the path on; language tags are parsed once per distinct tag.
`next_item` returns an owned copy of the lent item.

Escaped prefixed local names expand punctuation escapes and retain percent
sequences. Reified triples produce an RDF reification link with an explicit or fresh reifier. Nested reification uses the shared depth limit. RDF 1.2 annotations assert the base triple and stream reification links and annotation properties in the same graph. The focused tests do not establish full
conformance.

## Performance

`cargo bench --bench comparison` reads and writes a generated 200,000-statement
corpus with this crate and with oxttl, rio, sophia and turtle-syntax; the
scheduled competitor-watch workflow runs it on a hosted runner. Instructions
retired per read of the corpus (macOS, `BENCH_SUBJECT`, net of setup):

| Reader | Turtle | TriG |
| --- | ---: | ---: |
| `lend_item` | 1,147 M | 1,215 M |
| `next_item` (owned) | 2,009 M | 2,188 M |
| rio | 883 M | 911 M |
| sophia | 1,394 M | 1,465 M |
| oxttl | 2,231 M | 2,382 M |
| turtle-syntax | 3,805 M | – |

Before the lending reader, `next_item` took 2,284 M (Turtle) and 2,461 M
(TriG). The reader's memory is bounded by its read-ahead, token limit,
prefix count and nesting depth, not by the document.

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


## W3C syntax conformance baseline

The offline syntax harness runs 496 positive and negative cases from the
[pinned W3C test suite](https://github.com/w3c/rdf-tests/tree/5a757a566e106f930935714f77ed818a96070d16).

| Suite | Pass | Unsupported | Fail |
| --- | ---: | ---: | ---: |
| Turtle 1.1 | 168 | 0 | 0 |
| TriG 1.1 | 213 | 0 | 0 |
| Turtle 1.2 | 77 | 0 | 0 |
| TriG 1.2 | 38 | 0 | 0 |

The [per-case snapshot](tests/w3c/expected.tsv) distinguishes
unsupported features and resource limits from failures, including when a
negative case hits a reader limitation. The suite checks syntax acceptance
through EOF.


## W3C evaluation conformance baseline

The evaluation harness runs 346 cases from the same pinned W3C revision.
It compares Turtle graphs against N-Triples and TriG datasets against
N-Quads, allowing a single bijection of blank nodes across each result,
including graph names and nested triple terms.

| Suite | Pass | Unsupported | Fail |
| --- | ---: | ---: | ---: |
| Turtle 1.1 | 145 | 0 | 0 |
| TriG 1.1 | 143 | 0 | 0 |
| Turtle 1.2 | 32 | 0 | 0 |
| TriG 1.2 | 26 | 0 | 0 |

The [evaluation snapshot](tests/w3c/eval/expected.tsv) records every case.
All 346 evaluation inputs also pass a writer round trip with explicit
prefix declarations, using the same independent expected graph or dataset.
N-Quads cannot represent empty named graphs. The reader's separate
graph-event tests check preservation of those declarations.
