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
`preserving_blank_node_labels` writes labels as they are instead: the caller
vouches that each names one node, and the writer refuses a node of another scope
and a label that Turtle cannot write.
An interrupted output write stops the writer and may leave a partial item.
Writing an item never flushes the sink: the bytes may stay in a `BufWriter` or
compressor until `flush` or `finish`. The writer makes one sink write per item,
so buffer a sink whose writes are expensive.

`TurtleEncoder` is the encoder inside the writer, for a document that is collected in
memory. It appends the same text to a `Vec` of the caller, without `async` and without
I/O, and has the same options. `encode_triple`, `encode_dataset_item` and `encode_prefix`
append, and `finish` ends the open statement. Several tasks can write one document in
pieces: `with_declared_prefixes` gives an encoder the prefixes that the first piece
declares, so that it uses them and does not declare them again. The documentation of
`TurtleEncoder` shows this.

To have only the prefixes that a document uses, all at its top, without reading the data
twice, store the body first. `with_deferred_header`, on the writer and the encoder, leaves
the version and the declarations out of the text. `finish_with_header` of the writer, or
`header` of the encoder, then gives a `TurtleHeader` to put in front of the body.

`write_triple` and `write_dataset_item` take borrowed statements: a
`TripleView`, `QuadView` or `DatasetItemView` of the caller's own text, a
reference to an owned structural value, or an item that `TurtleReader` lent.
All take the same path, and none is copied before it is encoded. An `IriView`
is proof of validation: it comes free from an `iri_rfc3987::Iri`, or from
`IriView::parse`, which validates text once and can be kept.
`IriView::new_unchecked` is for text that another component has validated.

`xsd:integer`, `xsd:decimal`, `xsd:double` and `xsd:boolean` literals are
written as bare tokens (`1`, `-0.50`, `1e0`, `true`) when the lexical form is
exactly the Turtle token of the datatype, so reading gives back the identical
literal; `01` and `+1` keep their spelling, and `1.`, `INF` and `TRUE` stay
quoted. `with_literal_style(LiteralStyle::Quoted)` quotes every literal.

The writer supports RDF 1.1 and RDF 1.2 terms, including RDF 1.2 directional
literals and bounded triple terms. It announces RDF 1.2 on the first item
when selected; `without_version_announcement` leaves the optional announcement
out, so that a document without RDF 1.2 terms stays readable for RDF 1.1 tools.
`begin_anonymous` writes a statement whose object is an anonymous node `[ … ]`.
`write_property` and `begin_nested_anonymous` add its properties one at a time
and `end_anonymous` closes it. The writer holds one predicate for each open node,
however many properties the node has. Anonymous nodes may nest as deep as the reader
accepts, see [Nesting](#nesting). Create a writer with `WriterLimits` to enable bounded prefix
bindings. `write_prefix` emits each declaration before using its binding.
`with_known_prefixes` takes the prefixes that a document may use, and the writer
declares each one just before the first statement that uses it. The document then
declares only what it uses, without being read twice or held in memory.
`with_generated_prefixes` does the same for namespaces without a prefix: the writer
makes one up from the words of the namespace, up to a maximum number, and none for a
namespace of more than 2,048 bytes.
`finish_with_prefixes` returns the declared prefixes, and `with_prefixes` starts a
document with them: write it twice to have all declarations at the top.
Prefix bindings, prefixed-name expansion, base resolution and IRI
abbreviation use [iri-namespace](https://crates.io/crates/iri-namespace).
The writer picks the longest matching namespace, escapes `PN_LOCAL`
punctuation in the local name, and emits a full IRI when no namespace
matches or the local name cannot be written. Rebinding a label affects
later items only.

## Whole documents in one canonical form

With the feature `document-writer`, `DocumentWriter` writes a graph in
[canonical form 1](https://legra-ai.github.io/rdf-turtle-codec/docs/deterministic-serialization/#form-1-turtle-layout):
the same graph always gives the same text, and a small change to the graph is a
small change to the text. It takes the subjects of an `OrderedGraph` of
[rdf-canonical-form](https://crates.io/crates/rdf-canonical-form), which puts
the statements in order and nests blank nodes where they are used. The writer
does no I/O: it hands over its buffer after each subject, and the header at the
end, because the header declares only the prefixes that the text uses.
`DocumentWriter::names` tells which IRIs of a statement need a prefix, and
`RdfVersion::of_triple` whether the document has to announce RDF 1.2.

A dataset becomes a TriG document in the same way. Its default graph comes first,
without braces, and `DocumentWriter::begin_graph` and `DocumentWriter::end_graph`
stand around the subjects of each named graph.

Characters that nobody sees, or that change how the text around them is shown,
are written as codes in strings and IRIs, such as `\u200B` for the zero-width
space, so that they cannot hide a difference between two documents. The list is
[`InvisibleCharacters`](https://legra-ai.github.io/rdf-canonical-form/invisible/) of
rdf-canonical-form. An IRI with such a character is never a prefixed name. Tab,
line feed and carriage return in strings keep their usual forms, and comments,
which have no codes, stay as they are. `TurtleWriter` does none of this.

Comments are not part of a graph, but they can go along.
`TurtleReader::with_comments` keeps them, and `take_comments` hands over each
one with what it belongs to: what follows a comment that has its own line, or
what stands before a comment at the end of a line. Give them to the
`OrderingStage`, and the writer puts them back at the same statement, wherever
that is now. `StartComments`, `PrefixComments` and
`DocumentWriter::comment_at_end` are for those of the document itself. Without
this, `TurtleReader::comments` tells how many there are and where the first one
is, so that a program can warn before it writes a document without them.

## Reading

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
resolved IRIs, the retained prefix count and the [total length of the namespaces](#prefixes). Input read-ahead is 2 KiB unless the caller sets another [memory budget](#memory), growing only to hold the tokens of one parsing
step; tokens are scanned in place, and the reader keeps one current subject and predicate while streaming a list.
`TurtleReader::prefixes` reports the prefixes in force, and after the last item those the document declares.
Blank-node property lists and collections work in subject and object
positions. Empty collections use `rdf:nil`. Nonempty collections emit
`rdf:first` and `rdf:rest` triples as their members arrive, with no buffering
of the full list. RDF 1.2 triple terms remain quoted objects, including
when nested. [Nesting](#nesting) is bounded. List triples are emitted before the enclosing triple. Parse
failures and cancelled reads stop the reader. When the source fails, every
item of the statements that arrived whole comes first, and then the source's
error. A complete document requires reading to successful EOF.

`TurtleReader::lend_item` is the fast path: it lends each item as a small
`LentItem` handle, valid until the next pull, whose `item()` views the terms
as borrowed `&str` model values. The reader is a synchronous parse core over
an input window: the async shell only waits to refill the window, the core
runs over tokens already scanned, and a step that could run out of input
runs from a checkpoint and is undone until more bytes arrive. Tokens are
scanned and validated once, and carry positions into the window rather than
copies of their text. Terms held across items (a subject through its
predicate list, a predicate through its object list, open property lists
and collections) live in reference-counted slots that keep their short buffers,
so reading allocates nothing per term once warm. IRI tokens read more than
once resolve through a small table of recent IRIs; other prefixed names
expand with `Iri::with_suffix_in`, which validates only the suffix.
Language tags are parsed once per distinct tag. `next_item` returns an
owned copy of the lent item.

Escaped prefixed local names expand punctuation escapes and retain percent
sequences. Reified triples produce an RDF reification link with an explicit or fresh reifier. Reified triples may [nest](#nesting) as deep as property lists. RDF 1.2 annotations assert the base triple and stream reification links and annotation properties in the same graph. The focused tests do not establish full
conformance.

## Prefixes

`ReadLimits::prefixes` bounds how many prefixes there may be, and
`with_namespace_limit` how many bytes they and their namespaces may have
together: 4 MiB by default, room for 16,000 namespaces of 250 bytes. Beyond that
the reader stops with `ReadError::NamespaceLimit`. A namespace counts as it is
resolved: a relative one is about as long as the base, however short it is
written. A prefix that is declared again counts once, with its last namespace.

`with_resolved_iri_limit` bounds a single IRI that a prefix or the base makes
longer than it is written. An IRI that is written in full keeps the limit of a
token. When the base itself is longer than the setting, every relative reference
is a `ReadError::BaseLimit`. Without it nothing but the limit of a token applies.

## Nesting

Two limits bound how deep structures nest. `ReadError::NestingLimit` says which
one was exceeded and its value.

| Structures | Set with | Default | Most |
| --- | --- | ---: | ---: |
| Property lists `[ … ]`, collections `( … )`, reified triples `<< … >>` and annotations `{\| … \|}`, together | `with_nesting_limit` | 10,000 | none |
| Triple terms `<<( … )>>` | `with_triple_nesting_limit` | 32 | 128 |

The structures of the first row take no stack, however deep they are. Generated
OWL uses about three levels per class expression, so the default leaves room for
thousands of expressions inside one another. Memory grows only with the levels
that are open: about 1 KB per level, 9 MB for a document that nests 10,000 deep. A
level also holds terms, such as the predicate it is the object of, which a short
prefixed name can make long. All open levels, those of triple terms included, may
together hold 4 MiB of their text, or 32 times `token_bytes` if that is more.
`with_nested_text_limit` sets another limit. Beyond it the reader stops with
`ReadError::NestedTextLimit`.

A reified triple inside another one, `<< :s :p << :s :p 1 >> >>`, gives it only its
reifier, an IRI or a blank node. An annotation inside another one does the same. So the
triple terms that are read do not nest in one another, however deep the document does.

The triple term limit holds for every term that is read. A reified or annotated triple
is itself the triple term that its reifier reifies, so `<< :s :p <<( :s :p 1 )>> >>` takes
two levels. A triple term cannot contain a reified triple.

Triple terms are values that own their parts, so copying, comparing and dropping
one takes stack for every level. The highest limit, 128, is as deep as the N-Triples
and RDF/XML codecs go, and in a debug build takes less than half of a 2 MiB stack. The default is 32
because `rdf-structural-model` refuses to decode or walk deeper terms. The token
queue grows only when a deeper term needs it.

`TurtleWriter` has the same two methods and the same defaults, for anonymous nodes
and triple terms, and the same highest limit for triple terms.

## What the reader knows beside the terms

- `LentItem::blank_node_origin` tells whether the document labelled a blank node
  (`_:x`) or its syntax implied it (`[ ]`, `( )`, a reifier without a name).
  `TurtleReader::blank_node_origin` answers the same for an owned node. An
  implied node gets a label such as `_-0`, which every RDF syntax can write. The
  labels of the document stay as they are, and only one that starts with `_-` gets
  `_-d` in front, so it never meets the label of an implied node. Turtle, TriG,
  N-Triples, N-Quads and JSON-LD can write each of these labels. RDF/XML can write
  all but a document's own label that starts with a digit. A program that must
  give the same file again when it reads its own output doesn't keep the labels of
  implied nodes, but numbers them itself: see `BlankNodeLabel` in
  `rdf-structural-model`.
- `LentItem::datatype_origin` tells whether the document wrote the datatype of a
  literal (`"a"^^xsd:string`) or its syntax implied it (`"a"`, `"a"@en`, `1`), which
  RDF counts as one term. `TurtleReader::datatype_origin` answers the same for the
  item returned last. One answer is enough, because a statement has at most one
  literal: its object, or the object of its innermost triple term. The writer
  leaves `xsd:string` out unless the statement asks for it:
  `QuadView::from(&quad).with_datatype_origin(origin)`.
- `LentItem::statement_ordinal` numbers the statements of the document. All
  triples of one statement have its number, including those of its nested
  property lists, collections and annotations. In TriG each statement of a graph
  block has its own, and so has the block.
- `TurtleReader::position` is the byte offset and line of the item returned last,
  for a program that itself refuses a statement the grammar allows. It is worked
  out on request, so reading costs nothing more.
- `TurtleReader::error_position` is the byte offset and line of the token at
  which a pull failed. It does not depend on how the input was divided into
  reads.

```rust
use rdf_turtle_codec::{ReadError, TurtleReader};
use tokio::io::AsyncRead;

async fn check<R: AsyncRead + Unpin>(mut reader: TurtleReader<R>) -> Result<(), ReadError> {
    loop {
        match reader.lend_item().await {
            Ok(Some(item)) => println!("statement {}", item.statement_ordinal().get()),
            Ok(None) => return Ok(()),
            Err(error) => {
                if let Some(position) = reader.error_position() {
                    eprintln!("{position}: {error}");
                }
                return Err(error);
            }
        }
    }
}
```

## As a format for any program

A loader or a validator that takes any `OntologyFormat` of `owl-structural-model`
needs no codec of its own. With the feature `format`, `TurtleFormat` gives the
triples of Turtle documents, and `RdfFormat` of `owl-rdf-mapping` makes an ontology
of them:

```toml
rdf-turtle-codec = { version = "0.0", features = ["format"] }
```

This crate depends on no mapping to OWL. An error has its line, and the error of
this crate as its cause. One of the kind `Limit` is about a valid document that needs
more room, and one of the kind `Source` about the bytes that could not be read.

## Performance

`cargo bench --bench comparison` reads and writes a generated 380,000-statement
corpus with this crate and with oxttl, rio, sophia and turtle-syntax; the
competitor-watch workflow runs it on a hosted runner. Instructions retired
per read of the corpus (macOS, `BENCH_SUBJECT`, net of setup):

| Reader | Turtle | TriG |
| --- | ---: | ---: |
| `lend_item` | 679 M | 716 M |
| `next_item` (owned) | 1,688 M | 1,849 M |
| rio | 959 M | 987 M |
| sophia | 1,389 M | 1,474 M |
| oxttl | 2,226 M | 2,374 M |
| turtle-syntax | 3,746 M | – |

The scanner dispatches on a token's first byte through a byte-class table
and reads ASCII prefixed names inline, leaving escapes, `%` and non-ASCII
names to the full name grammar. The IRI table hashes a token's length and
its first and last eight bytes. Median time and peak heap on the hosted
runner (x86-64 Linux, five runs):

| Operation | This crate | rio | sophia | oxttl |
| --- | ---: | ---: | ---: | ---: |
| Read Turtle | 49.6 ms, 16 KiB | 53.0 ms, 17 KiB | 84.0 ms, 868 KiB | 196.1 ms, 3 KiB |
| Read TriG | 53.3 ms, 16 KiB | 56.3 ms, 17 KiB | 87.7 ms, 340 KiB | 201.8 ms, 3 KiB |
| Write Turtle | 24.6 ms | 34.7 ms | 98.4 ms | 64.5 ms |
| Write TriG | 30.0 ms | 39.7 ms | 106.8 ms | 67.8 ms |

The write rows were measured on an AMD EPYC 9V74 runner.
Hosted runners differ in processor. On AMD EPYC 7763 and 9V74 and Intel
Xeon 6973P runners, reads take 0.75 to 0.97 of rio's time.

The reader's memory is bounded by its read-ahead, 2 KiB by default, a 320-token queue,
a table of 32 IRIs of at most 1 KiB, the token limit, the prefix count, the
total of the namespaces, the nesting depth and the text that open levels hold,
not by the document.

## Memory

`TurtleReader::with_memory_budget` sets how many bytes the input window may
take. The budget changes speed and memory, never which items are read or when
one is returned: an item is returned as soon as its bytes have arrived, whatever
the size of the window. Beside it the reader has a fixed token queue of about
5 KiB, and the window grows past the budget where the tokens of one parsing step
need more, within the token limit.

```rust
use rdf_turtle_codec::{MemoryBudget, MemoryBudgetError, TurtleReader};
use tokio::fs::File;

fn roomy(reader: TurtleReader<File>) -> Result<TurtleReader<File>, MemoryBudgetError> {
    reader.with_memory_budget(MemoryBudget::new(64 * 1024))
}
```

`MemoryBudget`, `MemoryBudgetError` and `LengthHint` come from
[`memory-budget`](https://docs.rs/memory-budget/latest/memory_budget/reader/),
which the other codecs share. The default is 2 KiB and the smallest budget,
`MINIMUM_MEMORY_BUDGET`, 512 bytes; less is refused. A window larger than 2 KiB
starts at 2 KiB and doubles only while reads fill it, so a slow source never
pays for a large budget.

Time relative to the default, and peak heap, for a 10 MB document (median
of five hosted runners):

| Budget | Time, in memory | Time, `tokio::fs` | Peak heap, in memory | Peak heap, `tokio::fs` |
| ---: | ---: | ---: | ---: | ---: |
| 512 B | 1.17 | 6.28 | 13.8 KB | 15.9 KB |
| 1 KiB | 1.02 | 2.14 | 14.3 KB | 17.9 KB |
| 2 KiB (default) | 1.00 | 1.00 | 15.3 KB | 20.0 KB |
| 4 KiB | 0.99 | 0.74 | 18.9 KB | 24.8 KB |
| 16 KiB | 0.99 | 0.56 | 37.8 KB | 56.2 KB |
| 64 KiB | 0.99 | 0.52 | 111.5 KB | 179.2 KB |
| 256 KiB | 0.98 | 0.51 | 406.4 KB | 670.7 KB |

In memory a larger window gains nothing. Every read of a `tokio::fs::File` is a
round trip to another thread, and there 16 KiB gives most of the gain. The peak
is above the budget because it also counts the token queue, the term slots, the
old window while a larger one replaces it, and tokio's own file buffer.

### Many files

`into_buffers` drops the source and all state of its document and returns its
`ReaderBuffers`; `with_buffers` reads another document in them. No prefix, base,
blank-node scope or statement carries over, also when the earlier document
failed or was abandoned. `with_length_hint` passes a file's expected length: a
small file then gets a window of its own size and a large one the full budget at
once. A wrong hint changes no result.

`cargo bench --bench many_files` reads tiny files (time relative to a new
default reader per file, median of five hosted runners):

| | Time, in memory | Time, `tokio::fs` | Peak heap, `tokio::fs` |
| --- | ---: | ---: | ---: |
| New reader per file | 1.00 | 1.00 | 19.1 KB |
| Reused buffers | 0.84 | 0.98 | 18.7 KB |
| Reused, 64 KiB budget | | 0.89 | 24.5 KB |
| Reused, 64 KiB budget, length hint | | 0.92 | 19.7 KB |
| The same, files through one `tokio::fs::read` | | 0.53 | 21.5 KB |

Reuse saves three quarters of the allocations. For files, reading one that is
known to be small at once brings the most. The hint saves memory rather than
time.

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
