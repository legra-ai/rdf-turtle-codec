# Deterministic serialization

**Status: the design is decided, and implemented in part.** The order and the
Turtle layout of form 1 exist; most of the rest of
[The design](#the-design) does not yet, and a few points are still
[open](#open). [What is true today](#what-is-true-today) describes the
released writers. [rdf-toolkit, measured](#rdf-toolkit-measured) and
[RDFLib, measured](#rdflib-measured) report experiments that were run for
this design.

This page covers the whole codec family, not only Turtle: the four RDF
syntaxes ([rdf-turtle-codec](https://github.com/legra-ai/rdf-turtle-codec),
[rdf-line-codec](https://github.com/legra-ai/rdf-line-codec),
[rdf-xml-codec](https://github.com/legra-ai/rdf-xml-codec),
[rdf-jsonld-codec](https://github.com/legra-ai/rdf-jsonld-codec)), the three
OWL syntaxes
([owl-functional-codec](https://github.com/legra-ai/owl-functional-codec),
[owl-xml-codec](https://github.com/legra-ai/owl-xml-codec),
[owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)) and
the translation between them
([owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)).

## The problem, in plain language

An ontology kept in git is reviewed line by line. A reviewer wants to see one
changed line when one fact changed.

Most tools do not give that. An RDF file is a *set* of statements: the order
of the statements carries no meaning, so a tool may write them in any order.
Many tools write them in whatever order their internal tables happen to hold,
which changes from one save to the next. Statements that have no name of
their own (blank nodes, used for every OWL restriction and every list) get a
generated name such as `_:b12`, and the numbering shifts when anything is
added before them. The result: one new class, a thousand changed lines.

## Prior art: rdf-toolkit

The EDM Council's [rdf-toolkit](https://github.com/edmcouncil/rdf-toolkit)
solved this problem for FIBO, the Financial Industry Business Ontology. Built
by the EDM Council and its contributors, it rewrites every ontology file in a
fixed, sorted layout just before each commit, so that a change to an ontology
shows up as a small, readable diff. FIBO has been maintained this way for
years, and the ontology publisher that builds FIBO's releases uses the same
serializer.

This design builds on that work, with thanks. The sorted subject, predicate
and object order, the ontology header first, the inline form for blank nodes
and the one-statement-per-line layout all come from rdf-toolkit. Our stack
adds a canonical form of its own in the RDF 1.2 style, for all RDF and OWL
syntaxes, and an option, `--fibo`, that is compatible with the layout
rdf-toolkit writes for FIBO.

A **canonical form** is one fixed way of writing a document, chosen so that
two documents with the same meaning are written as exactly the same bytes.

## The goal as a contract

A canonical writer `W` of a named layout promises three things. Each one is
a test. All three assume the same prefixes: those the file declares and those
its `.namespaces` files supply.

1. **Order independence.** If two inputs are logically equal, `W` writes the
   same bytes for both, whatever the order of their statements and whatever
   their blank-node labels.
   - For an RDF writer, *logically equal* means the two graphs (or datasets)
     are isomorphic: equal up to renaming blank nodes.
   - For an OWL writer and for the OWL to RDF mapping, it means the two
     ontologies have the same header and the same set of axioms, compared
     with the structural model's own equality, which ignores the order and
     repetition of operands in set-valued constructs.
2. **Locality.** Adding, removing or changing one statement changes only
   lines inside the block of the subject it belongs to. The block of an
   anonymous node is the block of the named subject that contains it. Two
   stated exceptions: a change to a shared anonymous node also changes the
   lines that refer to it (see [Blank nodes](#blank-nodes)), and the first or
   last use of a namespace adds or removes its prefix line.
3. **Version stability.** For a fixed canonical form version, the bytes do
   not change between releases of the writer. Any change to the bytes is a
   new canonical form version.

Two things the contract does not promise. It does not preserve the author's own
layout: the output is a function of the statements, the prefixes, the base IRI
and, where the writer keeps them, the [comments](#form-1-comments) with what
they belong to. And canonical form 1 does not change any value:
lexical forms, language tags and IRIs are written as given
(`"01"^^xsd:integer` stays `01`). The FIBO layout (`--fibo`) applies the
three normalisations that rdf-toolkit applies, and reports each one; see
[The FIBO layout](#the-fibo-layout---fibo).

## What is true today

Audited at these revisions of `main`: rdf-turtle-codec `e3c375f`,
rdf-line-codec `2f2eadd`, rdf-xml-codec `e190f9c`, rdf-jsonld-codec `498a08b`,
owl-functional-codec `632b476`, owl-xml-codec `dc5f915`, owl-manchester-codec
`b72c288`, owl-rdf-mapping `4098a18`, rdf-structural-model `035e229`,
owl-structural-model `d228b0b`. Later releases can differ in detail; since
the audit, for example, the Turtle writer has gained a way to write anonymous
nodes.

Every writer is a pure function of the sequence it is given: no output
depends on hash-table iteration, addresses, time or random numbers. The hash
tables that exist are lookup-only (for example `src/prefix_table.rs:61` in
owl-xml-codec), and the random names in owl-rdf-mapping are scratch file
names (`src/index/governed.rs:36`). **No writer is independent of input
order, and none labels blank nodes from content.** Each row below is
order-preserving: reorder the input and the bytes change.

| Writer | Order of output | Grouping and abbreviation | Blank-node labels | Prefixes |
| --- | --- | --- | --- | --- |
| Turtle and TriG, `TurtleWriter` | Input order (`src/write.rs:16`) | `;` and `,` only for *consecutive* statements with the same subject (and predicate); `a` for `rdf:type`; graph blocks for consecutive quads (`src/write_group.rs:151-174`). No `[ ]`, no `( )`. Strings are always single-line with `\n` escapes (`src/write_encoder.rs:228-245`). | `_:b` + hex of the caller's label, with the hex scope in front for a node of another scope (`src/write_encoder.rs:96-110`) | The caller's, written where the caller writes them; a rebinding affects later items only (`src/write.rs:93-125`) |
| N-Triples and N-Quads, `LineWriter` | Input order, one record per call (`src/writer.rs:105-126`) | None (the format has none) | `_:b` + hex scope + hex label, or the caller's own label in the label-preserving mode (`src/record_encoder.rs:49-65`) | None |
| RDF/XML, `Writer` | Input order (`src/writer.rs:78-95`) | One node element for consecutive statements of a subject; a typed node element only when the subject's *first* statement is its `rdf:type`; plain literals become property attributes while the start tag is open (`src/writer.rs:35-38`). No nested nodes, no `rdf:parseType="Collection"`. | `rdf:nodeID="b<hex scope>_<hex label>"` (`src/writer/fragment.rs:161-168`) | Only `rdf` (and `its`) on the root (`src/writer/names.rs:56-59`); every other namespace is redeclared on each element as `xmlns:n` or a default namespace (`src/writer/node.rs:16`, `src/writer/statement.rs:19-48`) |
| JSON-LD, `JsonLdWriter` | Input order, one expanded item per quad (`src/writer.rs:89-93`); the indexed variant follows the backend's scan, which may be "in any order" (`src/writer/indexed.rs:71`) | The indexed variant folds lists through index probes under a work budget (`docs/indexed-from-rdf.md`); no grouping per subject | `_:b` + hex label, one scope per document (`src/writer/record.rs:239-251`) | None (expanded form) |
| OWL functional syntax, `FunctionalWriter` | Event order (`src/writer.rs:134-137`) | Operands in the order the model holds them | The caller's label, one scope per document (`src/writer.rs:325-342`) | The caller's, in the caller's order |
| OWL/XML, `OwlXmlWriter` | Event order (`src/writer/owl_xml_writer.rs:52-84`) | Operands in model order | The caller's label when it is an NCName, otherwise a hex encoding (`src/writer/node_id.rs:8-22`) | The caller's, in the caller's order |
| Manchester syntax, `ManchesterWriter` | Event order; only *consecutive* axioms about one entity share a frame (`src/writer/sink.rs:9-15`) | Frames and clauses as above | The caller's label, one scope | The caller's; longest namespace match (`src/writer/sink.rs:22-26`) |
| OWL to RDF, `emit_axiom` | Fixed inside one axiom: operands, then the main triple, then annotations (`src/encode/axiom.rs:22-24`). The order of axioms is the caller's. | Lists follow the operand order of the model (`src/encode/expression.rs:29`, `:94`) | `m0`, `m1`, … counted per axiom, in a scope the caller must make unique per axiom (`src/encode/encoder.rs:20-39`, `src/encode/axiom.rs:15-19`) | Not applicable |

Four further facts matter for the design.

- **Readers number anonymous nodes by position.** The Turtle reader labels
  each `[ ]` and each list cell with a counter (`src/read/core/names.rs:123-127`);
  the RDF/XML reader does the same (`src/terms.rs:20-24`). Read a file, add
  one restriction near the top, write it again: every later blank node gets a
  new label. This is the defect described at the top of this page.
- **Logically equal axioms can give different triples.** `EquivalentClasses`,
  `DisjointClasses` and the other set-valued axioms hold their operands in an
  `OperandSet`, whose equality ignores order but whose iteration returns the
  source order and "does not define a canonical encoding"
  (owl-structural-model `src/operand_set.rs:9-11`, `:23`). The mapping writes
  `left owl:disjointWith right` in that order (`src/encode/axiom.rs:60-65`).
  So two equal ontologies can become two different RDF graphs, not only two
  orders of one graph.
- **A total order on RDF terms already exists.** rdf-structural-model orders
  terms as IRI, blank node, literal, triple term; IRIs by text; literals by
  lexical form, then datatype, then language; blank nodes by scope and label
  (`src/order/mod.rs:1-5`, `src/order/term.rs:13-36`,
  `src/order/literal.rs:15-68`). It is consistent with equality and tested as
  total (`tests/term_order.rs`). It is not yet a *canonical* order: the blank
  node part depends on labels. owl-structural-model has no order on axioms or
  class expressions at all (they derive `Eq` and `Hash` only,
  `src/axiom.rs:11`, `src/class_expression.rs:11`).
- **The building blocks for bounded sorting exist.** owl-rdf-mapping already
  sorts a whole graph with bounded memory for the reverse direction: a
  `QuadIndexWriter` accepts quads in any order and seals a sorted run with
  seek by subject (`src/index/contract.rs:16-27`, `src/index/mod.rs:3-8`),
  using [sort-governor](https://github.com/legra-ai/sort-governor), which
  spills to a scratch directory the caller supplies and does all file I/O
  through [async-fs-io](https://github.com/legra-ai/async-fs-io). Its sort
  phases already put the ontology header first (`src/index/rank.rs:18-26`).
  Its subject order, however, is the order of CBOR encodings, which the code
  itself calls arbitrary (`src/index/key.rs:9-10`).

No crate in this family implements or depends on RDF Dataset Canonicalization
(RDFC-1.0). The only use in the organisation is rdflib-turbo, through a
patched in-memory implementation with a work budget (its ADR 0080).

## rdf-toolkit, measured

rdf-toolkit 2.0 was run for this design (the jar a FIBO contributor
installs, on OpenJDK 22, Apple M3 Max). Its sources on the `develop` branch
were read alongside. File and line references below are to
`src/main/java/org/edmcouncil/rdf_toolkit/`.

### Options in real use

| User | Invocation |
| --- | --- |
| FIBO pre-commit hook (`etc/git-hook/pre-commit` in rdf-toolkit; identical to the hook in a FIBO clone) | `--target-format rdf-xml` for `.rdf`, `turtle` for `.ttl`, with `--use-dtd-subset --inline-blank-nodes --infer-base-iri --omit-xmlns-namespace`; one JVM per staged file; skips paths containing `About` or `OWL` |
| [ontology-publisher](https://github.com/edmcouncil/ontology-publisher) (`publisher/utils/convertRdfFile.sh`) | `--source-format … --target-format rdf-xml` or `turtle`, with `--inline-blank-nodes --infer-base-iri --use-dtd-subset`; JSON-LD is produced with another tool |
| rdf-toolkit's own `etc/git-hook/serialize.sh` | `--use-dtd-subset -ibn -ibu` |

So one option set matters: **inline blank nodes, DTD subset, inferred base
IRI, targets RDF/XML and Turtle**. No public user of the labelled blank-node
mode, of `--string-data-typing explicit`, of the IRI pattern replacement or
of the JSON-LD target was found (search limited to the edmcouncil
organisation and GitHub code search).

The other options exist and work as documented: `--base-iri`,
`--short-iri-priority`, `--indent`, `--line-end`, `--leading-comment`,
`--trailing-comment`, `--string-data-typing`, `--override-string-language`,
`--use-default-language`, `--suppress-named-individuals`, `--iri-pattern`
with `--iri-replacement`, and the directory options `--source-directory`,
`--source-directory-pattern`, `--target-directory`,
`--target-directory-pattern`.

### A golden corpus

FIBO `master` at `33a92cd` has 296 `.rdf` files; the hook applies to 291 of
them, which include all 155 ontologies that `AboutFIBOProd.rdf` imports
(189,858 lines, 13.2 MB). **All 291 come out of rdf-toolkit byte for byte as
they went in.** The corpus uses a small part of RDF/XML: the DTD entity
block, sorted namespace declarations, typed node elements, nested blank
nodes, `rdf:parseType="Collection"`, `xml:lang`, and five datatypes. It
contains no `rdf:nodeID`, no generated prefix, no comment and no CDATA.

FIBO commits no Turtle; the publisher generates it. rdf-toolkit converted all
291 files to Turtle without error, which gives a second golden corpus.

### Rules, as observed

**Order.**

- Strings compare as Java strings do: by UTF-16 code unit. This equals code
  point order except that characters above U+FFFF sort before U+E000 to
  U+FFFF (observed: `"𐀀"` before `"\uFFFD"`).
- Subjects: those typed `owl:Ontology` first; then IRIs by full IRI; then
  blank nodes (`writer/SortedRdfWriter.java:500-540`).
- Predicates: `rdf:type`, `rdfs:subClassOf`, `rdfs:subPropertyOf`,
  `owl:sameAs`, `rdfs:label`, `rdfs:comment`, `owl:onProperty`,
  `owl:onClass`, then the rest by full IRI, not by prefixed name
  (`SortedRdfWriter.java:559-570`).
- Objects: IRIs and literals together by string value, blank nodes last. For
  equal strings, a language-tagged literal comes before a plain one, tags
  compare as strings, then datatypes (`comparator/ComparisonUtils.java:45-72`).
  Observed order: `"10"^^xsd:integer`, `"9"^^xsd:integer`, `"B"`,
  `"a"@EN-US`, `"a"@de`, `"a"@en`, `"a"`, `"a"^^xsd:token`, `"b"`.
- `rdf:type` values: `owl:NamedIndividual`, `owl:DatatypeProperty` and
  `owl:ObjectProperty` first, then by IRI (observed: `owl:ObjectProperty`
  before `owl:FunctionalProperty`).
- Blank nodes compare by content, recursively: lists before other nodes,
  then their sorted predicate and object maps
  (`comparator/BNodeComparator.java`).

**Blank nodes, inline mode.** A node that is the object of a statement is
written in place: `[ … ]` and `( … )` in Turtle, a nested node element and
`rdf:parseType="Collection"` in RDF/XML. A list with a literal member is
written in RDF/XML as nested `rdf:first` and `rdf:rest` elements. A node
that is never an object is written as a subject, `[]` in Turtle. No label
appears anywhere.

**Blank nodes, labelled mode** (the default). Labels are `blank1`, `blank2`,
… in sorted order, zero-padded to the width of the count.

**Prefixes.** Every prefix declared in the source is kept, used or not, and
written sorted by label (`Zed` before `abc`). `rdf`, `rdfs`, `owl` and `xs`
are added when their namespace has no prefix. A predicate whose namespace has
no prefix gets a generated one, `zzzns0001`, … The longest matching namespace
wins (`model/ReverseNamespaceTable.java`).

**RDF/XML layout.** XML declaration; with `--use-dtd-subset` a `DOCTYPE` with
one entity per prefix, and `&prefix;` at the start of every IRI attribute
value; `xml:base` on `rdf:RDF` with `--infer-base-iri`; one `xmlns` per line.
Tab indentation, `\n` line ends, a line holding one tab between node
elements, and no line end after `</rdf:RDF>`. The node element is the
preferred type if the subject has one, else its only type, else
`rdf:Description`; `owl:Thing` is ignored when there are two or more types
(`writer/SortedRdfXmlWriter.java:274-300`). One property element per line, no
property attributes. Text is escaped with `&amp; &lt; &gt; &quot; &apos;`.
`xsd:string` is implicit. `--omit-xmlns-namespace` only drops a default
`xmlns="…"` declaration; it changed nothing on the FIBO file tested.

**Turtle layout.** `# baseURI:` and one `# imports:` line per import, a
blank line, `@base`, sorted `@prefix` lines. Tab indentation. One predicate
per line ending in ` ;`, the final `.` on its own line. A list of several
objects puts each on its own line with ` ,`, and the closing `;` on its own
line. Numbers and booleans are always quoted with their datatype. A string
that contains a line break is written with `"""`; a string that contains `"`
but no `'` is written with single quotes; only the backslash is escaped
(`writer/SortedTurtleWriter.java:529-566`). Comments in the source are not
kept.

### Experiments

A 38-statement test ontology with restrictions, a union, a disjointness node
and literals of every kind was written as N-Triples and run in four modes
(RDF/XML and Turtle, inline and labelled).

| Experiment | Inline mode (FIBO's) | Labelled mode |
| --- | --- | --- |
| Shuffle the statements and rename every blank node, three seeds | Identical bytes, all three | Different bytes for two of three seeds (4 and 8 lines) |
| Add one restriction (4 statements) to a class that sorts early | Turtle +8 lines, RDF/XML +9 lines, nothing removed | One existing label renumbered as well (`_:blank8` → `_:blank9`) |
| Run the output through again | Turtle identical; RDF/XML identical except for the carriage-return case below | not tested |
| Add an unused prefix | Kept and written | Kept and written |
| A blank node used as object twice | **Written twice, exit code 0** | Shared label |
| A blank-node cycle reached from a named subject, or a self-loop | Exit code 1, `unable to generate/write RDF output`, a partial target file is left | not tested |
| Two blank nodes that refer only to each other | **Exit code 0, both statements absent from the output** | not tested |
| Malformed input, missing source | Exit code 1, no target file | same |

### Where the output is not stable, or not faithful

Recorded because a compatible implementation needs a defined answer for each
case. None of these occurs in a file that is already in rdf-toolkit's form
under FIBO's options, which is why FIBO round-trips exactly.

1. **Labelled mode, equal-looking nodes.** When two blank nodes have equal
   content, their order falls back to the parser's own label
   (`BNodeComparator.java`, "if all else fails, do a string comparison"), so
   it follows input order. Minimal example: the member list of a union and
   an equal member list of an `owl:AllDisjointClasses`; shuffling the input
   swaps `_:blank1` and `_:blank2`.
2. **Labelled mode, insertion.** Labels are ordinals, so a new blank node
   renumbers every node that sorts after it.
3. **Generated prefixes.** `zzznsNNNN` numbers follow the iteration order of
   a hash set of predicates (`SortedRdfWriter.java:184`, `:397-412`). Adding
   one statement with a predicate in a new namespace renumbered two existing
   prefixes: 23 lines removed, 26 added.
4. **RDF/XML trims literals.** Leading and trailing white space is removed
   from every literal (`SortedRdfXmlWriter.java:474`, `:535`):
   `"trail "` becomes `trail`, `"   "` becomes empty, `" 5 "^^xsd:integer`
   becomes `5`. The Turtle writer keeps them.
5. **RDF/XML and carriage returns.** A carriage return in a literal is
   written as a raw byte, which an XML parser reads back as a line feed.
6. **RDF/XML and control characters.** Characters that XML 1.0 cannot carry
   (`U+0001`, `U+FFFE`) are removed without an error.
7. **Inline mode and shared nodes.** A node referenced twice is duplicated:
   one node becomes two.
8. **Inline mode and unreachable cycles.** Statements are dropped without an
   error.
9. **Language tags.** `en-gb` in the input is written `en-GB`, and `EN-us`
   as `EN-US`: the region subtag is upper-cased and the language subtag is
   left as written.

Cases 4 to 9 change the data. Cases 1 to 3 are outside the option set that
FIBO and the publisher use.

### Baseline timing

Same machine, other work running at the time, so treat the numbers as a
baseline of the right size and not as a benchmark.

| Run | Wall time |
| --- | --- |
| The hook's way: one JVM per file, 291 files, RDF/XML to RDF/XML | 352 s (1.21 s per file) |
| The same, RDF/XML to Turtle | 342 s (1.18 s per file) |
| One JVM for the whole tree (`--source-directory`, 296 files, 13.2 MB) | 7.9 s (27 ms per file) |
| JVM start alone (`--version`) | 0.32 s |

A commit that touches five files therefore waits about six seconds. The
target for a native hook: under 50 ms per file including process start, and
the whole FIBO tree in under two seconds.

### Comparison

| Topic | rdf-toolkit 2.0 | This design |
| --- | --- | --- |
| Runtime | Java 11 or later | One native binary |
| Memory | Whole graph in memory | Bounded: sorter budget plus one statement |
| Order and layout, FIBO's options | As described above | The same bytes with `--fibo` (see [Compatibility](#compatibility-with-rdf-toolkit)) |
| Blank nodes that cannot be inline | Duplicated, dropped or exit code 1 | Typed error with `--fibo`; a content-derived label in form 1 |
| Labels and generated prefixes | Ordinals | Labels from content, prefixes from the namespace IRI; never a running number across the file |
| Values | Trimmed and filtered in RDF/XML | Never changed in form 1; with `--fibo`, three normalisations, each reported |
| CI | Rewrite and compare by hand | `--check` |
| Stability across releases | Not stated | Contract clause 3, enforced by frozen files |
| OWL syntaxes | Not covered | Canonical axiom and operand order |

## RDFLib, measured

[RDFLib](https://github.com/RDFLib/rdflib) is the widely used RDF library for
Python. We measured whether its writers give a layout that could be
reproduced byte for byte, as `--fibo` does for rdf-toolkit.

One FIBO file (477 triples) was loaded into RDFLib 7.6.0 twice, with the
statements inserted in two random orders under two Python hash seeds, and
written in three formats (measured 2026-12-24):

| RDFLib format | Lines that differ between the two runs |
| --- | --- |
| `turtle` | 56 |
| `longturtle` | 56 |
| `xml` | 976 |

The same graph gives different bytes, so there is no single output to be
compatible with. RDFLib does not promise a stable layout for these formats;
this is an observation about one file, not a fault. What we intend instead is
described under [RDFLib as an integration](#rdflib-as-an-integration).

## The design

Everything in this section is decided, except the points under [Open](#open).
None of it is implemented yet.

### Decisions at a glance

| Topic | Decision |
| --- | --- |
| Layouts | Two: [canonical form 1](#two-layouts), the default, and the [FIBO layout](#the-fibo-layout---fibo), selected with `--fibo` |
| Architecture | One shared ordering stage, one grouping writer per syntax; the streaming writers do not change ([why](#canonical-order-needs-the-whole-graph)) |
| Form 1 for Turtle | [RDF 1.2 style, four spaces, no header comments](#form-1-turtle-layout) |
| Order in form 1 | [Unicode code point order](#form-1-ordering-rules); objects are IRIs, then literals, then inline blank nodes |
| Prefixes in form 1 | [Every namespace gets one, except that of an ontology IRI; unused ones are dropped](#form-1-prefixes) |
| Project prefixes | A [`.namespaces` file](#the-namespaces-file) |
| Splitting and abbreviating IRIs | Only in the [iri-namespace crate](#one-crate-for-namespaces-iri-namespace) |
| Blank nodes | [Inline where possible, otherwise a label derived from content](#blank-nodes); a typed error under `--fibo` |
| Values | Form 1 changes no literal; `--fibo` applies three normalisations and reports each one |
| Names | The tool is [`graphfmt`](#the-tool-graphfmt); the shared library crate is `rdf-canonical-form` |
| Editors | A [language server and a thin VS Code extension](#editors) |
| Form versions | Earlier versions of our canonical form are not selectable, and the output carries no form marker |
| Publication | Form 1 is published as its own specification site; this page then becomes a guide |

### Two layouts

The tool writes one of two layouts, and there will not be a matrix of
options around them.

- **Canonical form 1** is our own form and the default. Turtle follows the
  RDF 1.2 style. It changes no value.
- **The FIBO layout**, selected with `--fibo`, writes the same bytes as
  rdf-toolkit 2.0 with the option set FIBO uses. It is the single historical
  layout. No other rdf-toolkit option is supported.

The two are different layouts: the same graph gives different bytes in each.
A project that moves from one to the other makes one reformatting commit.

The FIBO layout covers RDF/XML and Turtle, the two syntaxes for which
rdf-toolkit's output was measured. For every other syntax only form 1 exists.

### Canonical order needs the whole graph

To write the first line of a sorted file, a writer must know which statement
sorts first, and that may be the last one it is given. Our standing rule is
that the data never fits in memory.

The design is therefore layered. An *ordering stage* turns any input into an
*ordered graph*: something that can be scanned in canonical order and probed
for one subject's statements. A *grouping writer* per syntax consumes an
ordered graph. A source that is already ordered skips the ordering stage and
implements the same interface directly. The writer checks the order as it
reads and returns a typed error on the first violation.

Two alternatives were rejected: a separate self-sorting writer per syntax
(each syntax would carry its own sort, and callers that already hold sorted
data would sort again), and a writer that only accepts an ordered stream (it
cannot decide whether a blank node may be written inline).

- It is the shape two crates already converged on independently:
  owl-rdf-mapping's `QuadIndexWriter` → `QuadIndex` and rdf-jsonld-codec's
  `IndexedDataset` with demand-driven probes and a work budget.
- The streaming writers do not change. They stay the fast path and keep
  their present contract: a pure function of the input sequence.
- One ordering stage serves all four RDF writers and both layouts. It
  therefore supports two sort orders.

Memory bound, for input of any size:

| Part | Bound |
| --- | --- |
| Ordering stage | The sort-governor budget (one process-wide ceiling shared by all sorts); spill files in the caller's scratch directory |
| Blank-node analysis | The same budget; work proportional to the statements that touch blank nodes |
| Grouping writer | One encoded item (`WriterLimits::item_bytes`), the prefix table (`WriterLimits::prefixes`), one cursor per open nesting level, nesting capped at 32 as today (`src/write.rs:48`) |

The libraries perform no file I/O of their own choosing: the sink stays a
caller-supplied `AsyncWrite`, and spill storage is the caller's
`SorterHandle` with its scratch root. An ontology file of FIBO's size sorts
in memory; the spill path exists so that the same code is correct for a
graph that does not fit.

### Form 1: ordering rules

**Strings** compare by Unicode code point.

**Terms.** IRIs compare by their full text, never by prefixed name: renaming
a prefix must not reorder a file. Literals compare by lexical form, then
language tag (none first), then datatype IRI, then base direction. Triple
terms compare by subject, predicate, object.

**Subjects**, in three tiers: ontology headers; all other IRI subjects by
IRI; anonymous subjects that could not be inlined, by content. Subjects are
not grouped by type.

**Predicates** inside a subject: eight leading predicates, the same eight
that rdf-toolkit puts first: `rdf:type` (written `a` in Turtle),
`rdfs:subClassOf`, `rdfs:subPropertyOf`, `owl:sameAs`, `rdfs:label`,
`rdfs:comment`, `owl:onProperty`, `owl:onClass`. Then all others by IRI.

**Objects** inside a predicate: first IRIs, then literals, then inline blank
nodes, each group in code point order. There is no list of preferred types;
`rdf:type` values sort like any other IRIs.

**Named graphs** (TriG, N-Quads, JSON-LD): the default graph first, then
graphs by IRI, then graphs named by a blank node.

### Form 1: Turtle layout

- `PREFIX` and `BASE`, not `@prefix` and `@base`.
- A `VERSION "1.2"` line only when the file uses an RDF 1.2 feature.
- No header comments.
- OWL axiom annotations stay `owl:Axiom` nodes; they are not written with
  the `{| … |}` annotation syntax.
- Four spaces per indentation level, in every indented syntax.
- A single-line string is always written in double quotes, with `\"` for a
  quote inside it. There is no single-quoted form. A string that contains a
  line break is written with `"""`.

- Several values of one property are on one line if that line has at most 120
  columns, its indentation and the ` ;` or ` ,` after it included. Otherwise
  each has a line of its own. A column is one Unicode code point. The same
  rule holds for `rdf:type` and for the members of a list.
- A value that takes several lines never fits. A single value stays on the line
  of its property, however long it is.
- A blank node with one property is on one line if it fits. Otherwise each
  property has a line of its own, and only the type may follow the `[`, as it
  may follow a subject. Without a type, the `[` ends its line.
- An empty list is `()`, wherever Turtle has lists. As a subject, as a property
  and in a triple term it is `rdf:nil`.
- `;` follows the last property of a subject, and the final `.` has a line of
  its own.

```turtle
PREFIX ex: <https://example.org/ont/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX skos: <http://www.w3.org/2004/02/skos/core#>

ex:Employee a owl:Class ;
    rdfs:subClassOf
        ex:Person ,
        [ a owl:Restriction ;
            owl:onProperty ex:worksFor ;
            owl:someValuesFrom ex:Organisation
        ] ;
    rdfs:label "employee"@en , "werknemer"@nl ;
    skos:definition """a person who works for an organisation
under a contract of employment"""@en ;
.
```

Adding a property never touches a neighbouring line. Adding a last value on a
line of its own also changes the comma of the line above it; Turtle has no
trailing comma. An edit inside a long definition is an edit to one line.

The `DocumentWriter` of this crate, behind the feature `document-writer`,
writes this layout.

### Form 1: named graphs in TriG

The default graph comes first and looks as it does in Turtle, without braces. So
a TriG document without named graphs is a Turtle document. The named graphs
follow, in the order that rdf-canonical-form gives them:

```trig
PREFIX ex: <http://example.org/>

ex:shop a ex:Shop ;
.

GRAPH ex:orders {
    ex:order-1 a ex:Order ;
        ex:total 25 ;
    .

    ex:order-2 a ex:Order ;
        ex:total 40 ;
    .
}
```

- Each graph has one block, which starts with `GRAPH` and its name.
- In the block everything has four more spaces. They count for the 120 columns
  of a line.
- One empty line stands between two subjects and between two blocks, none after
  the opening brace or before the closing one.
- A graph that is declared without statements stays, as a block with nothing in
  it.
- The prefixes are declared once, at the top.
- A comment above a block, or on the line that opens it, stays with the graph. A
  comment below everything in a block stays there.

### Form 1: comments

A graph has no comments, but a file does. Form 1 keeps them with what they
belong to, so that they move with it when the order changes.

- A comment on a line of its own belongs to what comes next: a subject, a
  property, a value or a prefix. With nothing after it in its block, it stays
  at the end of that block.
- A comment at the end of a line belongs to what that line says: to all values
  of a property if they are on that line, else to the last value on it. If the
  line only begins something, as `ex:a # why` does, the comment goes above it.
- Comments before the first directive stay at the top. In a file without
  directives, those directly above the first subject belong to that subject.
  The comments of a prefix that is not written go to the top.
- The text never changes, and comments at one place keep their order. An empty
  line after a comment stays between subjects, and is dropped inside one.
- A value with a comment has a line of its own. Comments do not count for the
  120 columns.
- Only one comment can end a line. When a statement that occurs twice has
  several, they go above it.
- Three comments that the OWL API writes into every file say nothing of their
  own, and a tool that writes form 1 leaves them out: the banner of a section
  (`// Classes`), "Generated by the OWL API (version …)", and a comment that is
  only the IRI of the subject below it. It reports how many. A comment that
  differs in any way stays.

### Form 1: prefixes

**Every namespace gets a prefix.** Prefixed names are shorter and easier to
read than full IRIs, so form 1 uses them wherever Turtle allows it. When no
source knows a prefix for a namespace, one is
[generated](#generated-prefixes).

**Unused prefixes are dropped.** A prefix counts as used only if a name in the
text has it: a list in parentheses does not use `rdf:`. A prefix line changes only when the use of a
namespace starts or stops.

**Where a prefix comes from.** The first source that knows the namespace
wins:

1. the file's own prefixes;
2. the `.namespaces` file in the file's own directory;
3. `.namespaces` files in parent directories, up to the repository root (the
   nearest directory that holds `.git`, else `/`); a nearer file wins;
4. the built-in table of the iri-namespace crate;
5. a generated prefix.

A label means one namespace per file. If a nearer source already uses a label
for another namespace, the farther mapping is skipped and the search goes on.

There is no personal `~/.namespaces` lookup: the result must not depend on
who runs the tool.

**Order of the prefix block.** By label length, shortest first, then
alphabetically within each length. In the example, `ex` comes first, then
`owl`, then `rdfs` and `skos`. Within one length the namespaces line up in a
column with a single space and no padding, and very long prefixes come last.

**The IRI of an ontology asks for no prefix.** Its namespace is that of a
catalogue or a version, and seldom has another name in it. So the IRI of a
subject with the type `owl:Ontology`, and the objects of `owl:imports`,
`owl:versionIRI` and `owl:priorVersion`, are names only if a source other than
generation, or another name in the file, has a prefix for them.

**IRIs that stay full.** Three more cases are written as `<…>`:

- the IRI has no split into a namespace and a local name, for example
  `urn:uuid:…` or `mailto:…`;
- the local name would be empty, so the IRI is the namespace itself;
- the local name would need a Turtle escape. Form 1 never writes an escaped
  local name such as `ex:a\/b`.

**Base.** `BASE` is written when the caller supplies a base IRI. The library
never infers one.

### The `.namespaces` file

A project can keep its prefixes in a file named `.namespaces`, so that every
file in the project uses the same ones. Each line holds a prefix and its
namespace, separated by a space. A line that starts with `!` excludes files:

```text
ex https://example.org/ont/
skos http://www.w3.org/2004/02/skos/core#
!vendor/*.ttl
```

- **Lookup** follows the list above: a file's own prefixes come first, then
  the nearest `.namespaces`, then its parents.
- **Conflicts.** Two conflicting mappings inside one `.namespaces` file are a
  typed error that names both lines.
- **Exclusions.** `!pattern` uses gitignore-style patterns, relative to the
  directory of that `.namespaces` file and limited to it. A matching file is
  not touched at all: not one byte changes. This is for datasets copied from
  elsewhere.

**Generating and updating it.** A `graphfmt` subcommand creates a
`.namespaces` file or updates an existing one from the RDF files of a
project. It follows the same rules as formatting: labels come from the same
sources in the same order, missing ones are generated by the same algorithm,
excluded files are left alone, conflicting mappings are an error, and
near-duplicate namespaces are reported and never merged.

### One crate for namespaces: iri-namespace

[iri-namespace](https://github.com/legra-ai/iri-namespace) is the only crate
that decides where an IRI splits into a namespace and a local name, and
whether and how it can be abbreviated. That covers escaping rules, the
exceptions above, the choice of prefix, generated prefixes, clashes and
near-duplicates. No codec, and not the tool either, carries its own splitting
logic, so all syntaxes agree.

Today the crate has the prefix map, longest-match abbreviation and the
local-name rules per syntax. The built-in table of well-known namespaces,
prefix generation and near-duplicate detection are new work.

#### Generated prefixes

- **Readable first.** The label comes from the namespace IRI: its last
  meaningful path segment, or the host label when there is none.
  `https://example.org/finance/loans/` gives `loans`.
- **Clashes.** A generated label is checked against every prefix already
  known: declared in the file, in `.namespaces`, and built in. On a clash,
  further segments of the IRI are put in front, then the host label:
  `finance-loans`. A digest suffix is the last resort. A counter is never
  used, because counters renumber.
- **Independent of statement order.** Namespaces that need a label are
  handled in code point order.
- **Always reported.** The tool warns about each generated prefix, with or
  without a clash, so that a person can choose a better one.
- **Stable afterwards.** Once written, the prefix is one of the file's own
  prefixes and is found first on the next run.

RDF/XML in form 1 uses the same algorithm: there a property *must* have a
prefix. The FIBO layout does not use it.

#### Near-duplicate namespaces

A common mistake is a namespace that is almost a known one, for example
`https://www.w3.org/2004/02/skos/core#` where the SKOS namespace starts with
`http:`. The two are different IRIs, so every term under the wrong one is a
different term.

The tool warns and names both IRIs and the known prefix. It never rewrites
the IRI, because that would change the data. `--check` fails on it.

### The FIBO layout (`--fibo`)

The FIBO layout is compatibility with the layout rdf-toolkit writes for FIBO.
It follows the rules recorded under [Rules, as observed](#rules-as-observed):
UTF-16 string order, rdf-toolkit's object order with its three preferred
types, `@prefix`, every prefix declared in the source, tabs, the `# baseURI:`
header, and single quotes for a string with `"` but no `'`. The form 1 rules
for prefixes, `.namespaces` mappings and generated labels do not apply.
Beyond that:

- **DTD entities are on** in RDF/XML, as in FIBO's option set. Form 1 does
  not write them.
- **A blank node that cannot be written inline** (referenced twice, or part
  of a cycle) is refused with a typed error that names the node. It is never
  duplicated or dropped.
- **Three literal normalisations** are applied, as rdf-toolkit does: trimming
  white space, carriage return to line feed, and an upper-case language
  region. Each changed literal is reported on standard error. A scan of a
  local FIBO clone (commit `2d73435a4`) found 0 of 49,134 literals affected.

Acceptance test: each of the 291 FIBO files is reproduced byte for byte as
RDF/XML, and each matches rdf-toolkit's own Turtle output byte for byte.

#### Compatibility with rdf-toolkit

How hard is exact byte compatibility? This is an estimate; nothing has been
ported yet.

| Behaviour | Depends on | Difficulty |
| --- | --- | --- |
| String order | Java `String.compareTo` (UTF-16 code units) | Easy. Compare UTF-16 code units; for byte sort keys, encode supplementary characters as surrogate pairs. |
| Subject, predicate, object order; preferred types; leading predicates | rdf-toolkit's own comparators, about 900 lines | Moderate. A faithful port, checked against the corpus. |
| Blank-node content order in inline mode | Recursive comparators with an exclusion list | Moderate to hard: the part most likely to hide a surprise. FIBO exercises it widely, which makes the corpus a strong test. |
| RDF/XML bytes | rdf-toolkit's own indenting XML writer and Apache Commons Text `escapeXml10` | Moderate. All fixed rules: escapes, entity references, the tab-only separator line, no final line end. |
| Turtle bytes | rdf-toolkit's own writer | Easy to moderate. |
| Reading FIBO's files the same way | RDF4J's RDF/XML parser: DTD entities, `xml:base`, collections, language-tag normalisation | Our reader already expands local entities and reads collections; tag normalisation is the one RDF4J behaviour to match (case 9 under [Where the output is not stable, or not faithful](#where-the-output-is-not-stable-or-not-faithful)). |
| Generated prefix numbering, labelled-mode ties | Java `HashSet` iteration order, parser labels | Not needed: outside FIBO's option set. |

Byte equality is promised for **files that are already in rdf-toolkit's form
under FIBO's options**. What remains is deterministic and specified by about
3,400 lines of Java that we can read. The risk is in details nobody wrote
down; the mitigation is the two golden corpora plus a differential test that
feeds generated ontologies to both programs.

### Blank nodes

This is the hard part. A blank node has no name, so its place in the order
and its label must come from what it says.

**Step 1: write no label at all where the syntax allows it.** Both layouts do
this.

- A well-formed list becomes `( … )`.
- A blank node that is the object of exactly one statement becomes an inline
  `[ … ]` at that place.
- A blank node that is never an object (an `owl:AllDisjointClasses` node, an
  `owl:Axiom` annotation node, a negative property assertion) becomes a
  subject-form `[] …` block after the named subjects.

For an ontology produced by the OWL mapping this covers every structural
blank node: the mapping requires each such node to be the object of at most
one statement. FIBO's 291 files contain no labelled blank node at all.

**Step 2: order anonymous siblings by content.** Each blank node gets a
*content key*: a bounded prefix of its own canonical statements followed by
a *content digest*, a BLAKE3 hash of its complete canonical closure in which
every nested blank node is represented by its own digest. For the FIBO layout
the resulting order must equal rdf-toolkit's recursive comparison on the
corpus; if a bounded key cannot reproduce it, the comparison is done by
probing both nodes instead.

**Step 3: label what cannot be inlined** (form 1 only; the FIBO layout
returns a typed error). A node that is referenced twice or more, that names
a graph, that occurs inside a triple term, or that an OWL syntax must name
gets the label `_:c` plus the first 16 hex digits of its content digest. Two
distinct nodes with the same digest are numbered by the canonical position of
their first reference.

**Cycles.** A group of blank nodes that refer to each other in a cycle gets
the RDFC-1.0 refinement, for that group only, under a typed work budget. When
the budget runs out, or before the refinement exists, the writer returns a
typed error. It never falls back to input labels and never drops or
duplicates a statement. OWL 2 DL does not allow such cycles. Exact RDFC-1.0
output, which uses SHA-256, is offered separately, as a mode of the canonical
N-Quads writer, for callers who need signatures.

**Author-chosen labels.** A library option keeps the input labels of
anonymous individuals. Its documentation says that order independence then
holds only for equal labels. The tool does not offer it.

Why not RDFC-1.0 for every blank node:

| | Inline plus content-digest labels | RDFC-1.0 for all blank nodes |
| --- | --- | --- |
| Label after an unrelated edit | Unchanged | Labels are `c14n0`, `c14n1`, … issued in hash order: one new blank node can renumber many others |
| Label after an edit to the node itself | Changes, at the node and at each reference | Changes, and may renumber others |
| Memory | Bounded; several sort passes | The published algorithm keeps a map from every blank node to its quads in memory |
| Cycles among blank nodes | Not defined by a plain digest | Handled |
| Worst case | Typed work budget | "Poison" graphs take factorial time; needs a work budget |
| Interoperability | Our own form | Bytes other tools can reproduce; needed for signing |

**Cost.** Unordered input with blank nodes needs three bounded sort passes:
by subject; then the blank-node analysis; then the final order with blank
nodes replaced by their content keys. Input without blank nodes needs one.

### RDF/XML

What our writer has to gain, for both layouts:

- namespace declarations on the root only (today's writer redeclares
  `xmlns:n` on every node);
- typed node elements chosen from all the types of a subject;
- nested node elements for inline blank nodes, `rdf:parseType="Collection"`,
  and the nested `rdf:first` / `rdf:rest` form for lists with literal
  members;
- property elements only, one per line.

The current writer supports none of these, so this is the largest of the
syntax slices.

Form 1 in RDF/XML uses four-space indentation, form 1's ordering and prefix
rules, `rdf:nodeID` with a content-derived label for a shared node, literals
exactly as given, and a typed error for a character XML 1.0 cannot carry. A node
with the type `owl:NamedIndividual` has that element, and any other node the
element of its first type; the other types are `rdf:type` properties. It writes
no DTD entity block; the library can, as an option that is off by default and
that the tool does not offer. The FIBO layout has the entity block, tabs and
rdf-toolkit's exact bytes.

### Which layer owns what

| Layer | Owns |
| --- | --- |
| rdf-structural-model | The canonical term order as a pure, versioned comparison and a byte sort key, for both layouts. No I/O, as today. The existing `Ord` is unchanged: stores may rely on it. |
| iri-namespace | Every split of an IRI into namespace and local name, every abbreviation, the built-in prefix table, generated prefixes, clashes and near-duplicates. |
| `rdf-canonical-form` (new crate) | The ordered-graph interface (scan in order, probe one subject), the ordering stage on sort-governor with both sort orders, the order check for pre-ordered sources, and the blank-node analysis with its work budget. Shared by all RDF writers. Its README explains how it differs from W3C RDF Dataset Canonicalization (RDFC-1.0): it defines a readable document order for diffs, not a canonical labelling for signatures. |
| Each RDF codec | A canonical document writer for its syntax: grouping and layout only, with the layout as a parameter. |
| owl-structural-model | The canonical order of operands inside set-valued constructs and a canonical sort key for axioms. **Neither exists today.** Ordered constructs keep their order. |
| Each OWL codec | A canonical document writer: prefixes, header, imports sorted, ontology annotations sorted, declarations by entity kind and IRI, then axioms. |
| owl-rdf-mapping | A canonical emission mode: operands put in canonical order before an axiom is mapped. Its index moves onto the shared ordering stage later. |
| `graphfmt` | A library and a command line on top of it: files, `.namespaces`, conversion, reports, exit codes, the git hook and the language server. |

Canonical axiom order for the OWL syntaxes: axioms are grouped by their
*primary entity* (the entity whose Manchester frame the axiom belongs to;
the Manchester writer already computes it, `src/writer/placement.rs`),
entities by IRI; inside an entity by axiom kind in the order of the OWL 2
structural specification, then by operands. Axioms without a named primary
entity come last.

### The tool: graphfmt

The tool is named `graphfmt`: the crate, the command, the Python and npm
packages and the VS Code extension all carry that name. It is a library as
well as a command line, so an editor, a build or another program can use the
same code.

- **No options means form 1.** `--fibo` selects the FIBO layout. Until form 1
  is implemented, running without `--fibo` is a typed error that says so.
  Form 1 must be settled before the first public release.
- **No style options and no options that change data.** There is one layout
  per form. Passing an rdf-toolkit option that is not supported is a typed
  error that names it; none is silently ignored. Options that select input
  and output files, syntaxes and directories exist.
- **`--check`** writes nothing. It exits with code 1 and lists the files that
  would change or that use a near-duplicate namespace.
- **A pre-commit hook** rewrites the staged files in place and stages them
  again, in one process for all files.
- **A subcommand** generates or updates [`.namespaces`](#the-namespaces-file).
- **Safe replacement.** A target file is replaced atomically and only on
  success; no partial file is left.
- **Speed target**: see [Baseline timing](#baseline-timing).

#### Exit codes

Each failure comes with a typed error on standard error.

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | `--check` found files that would change, or a near-duplicate namespace |
| 2 | Usage error |
| 3 | The input does not parse (file, line, column) |
| 4 | The graph cannot be written in the requested form, for example a shared blank node under `--fibo`; names the node or statement |
| 5 | I/O error |
| 6 | A work or memory budget was exhausted |

With several files, every file is processed and every failure is reported.
The exit code is the code of the first real failure; 1 is returned only when
nothing failed.

#### Converting between syntaxes

`graphfmt` can read one syntax and write another. Some conversions lose
something: a Turtle file has no place for named graphs, for example. The tool
finds every loss first and reports it before it writes the first byte. No
loss is silent.

#### Editors

A *language server* is a background program that gives any editor the same
formatting and the same warnings. `graphfmt` gets one, built on the same
library. The VS Code extension stays thin: it starts the server and holds no
formatting rules of its own.

All library code stays asynchronous and streaming with bounded memory. The
command line is the boundary: it owns the runtime, the scratch directory and
the budgets.

### RDFLib as an integration

[RDFLib's own writers](#rdflib-measured) are not a layout to reproduce, so
there is no third layout for them. The intended integration is a separate,
named format, backed by `graphfmt`, that RDFLib users can ask for. RDFLib's
own `turtle`, `longturtle` and `xml` formats keep working exactly as they do.

### Round-trip and conformance

Canonical writers are additions. The readers and the streaming writers do
not change, so the W3C syntax and evaluation suites keep passing. New
acceptance tests:

1. **FIBO, RDF/XML.** Each of the 291 files at a pinned commit is reproduced
   byte for byte under `--fibo`.
2. **FIBO, Turtle.** Each file's Turtle under `--fibo` equals rdf-toolkit
   2.0's output, committed as expected files.
3. **Differential.** Generated ontologies within the faithful range go
   through both programs; the bytes must be equal. rdf-toolkit needs a JVM,
   so this runs as its own job with the jar pinned by digest.
4. **Round trip over the W3C suites.** Read, write in form 1, read again;
   the result must be isomorphic to the first reading.
5. **Idempotence.** write → read → write gives identical bytes, in both
   layouts.
6. **Shuffle.** A random permutation of the statements and a random renaming
   of the blank nodes give identical bytes. For the OWL writers: a random
   permutation of axioms and of the operands of every set-valued construct.
7. **Locality.** Add or remove one random statement; every changed line lies
   inside the block of that statement's named subject, or is a prefix line.
8. **Frozen bytes.** A committed corpus with its expected output per layout.
   A change to any byte fails the build until the form version is raised.
9. **Bounded memory.** Canonicalise a generated graph several times larger
   than the sorter budget under a memory cap.
10. **Reverse mapping.** Axioms → canonical Turtle and RDF/XML → read →
    reverse mapping gives the same set of axioms.
11. **No silent change.** Each of the nine cases under
    [Where the output is not stable, or not faithful](#where-the-output-is-not-stable-or-not-faithful)
    that can occur in one of our layouts has a test that expects the
    documented typed error or report.
12. **Prefixes.** Lookup order, conflict errors, untouched `!pattern` files,
    generated labels and clashes, near-duplicates, and the IRIs that stay
    full.
13. **Conversion.** Every kind of loss is reported before output starts.
14. **Speed.** The FIBO tree against the baseline, published in the docs.

## Slice plan

The work comes in four stages. Within a stage, each numbered slice is one
pull request, shippable by itself.

**Stage 1: RDF/XML, the tool, and the FIBO byte test.**

1. **rdf-structural-model**: the canonical comparison and byte sort key, for
   both sort orders, with totality tests. No behaviour change.
2. **rdf-canonical-form** (new crate), part 1: the ordered-graph interface,
   the ordering stage on sort-governor with both orders, the order check;
   ground terms only; bounded-memory test.
3. **rdf-canonical-form**, part 2: blank-node analysis (references, lists,
   content order, content-digest labels) with a typed work budget; cycles
   reported as typed findings.
4. **rdf-xml-codec**: the canonical document writer with the FIBO layout, and
   whatever the reader needs to read FIBO's files identically.
5. **graphfmt**: the library and the command line with `--fibo`, `--check`,
   exit codes and the hook; the FIBO RDF/XML byte test, the differential test
   and the timing.

**Stage 2: Turtle, form 1 and `.namespaces`.**

6. **iri-namespace**: the built-in table, generated prefixes, clashes and
   near-duplicates.
7. **rdf-turtle-codec**: the canonical document writer, form 1 and the FIBO
   layout, with the FIBO Turtle byte test.
8. **rdf-xml-codec**: form 1.
9. **graphfmt**: form 1 as the default, `.namespaces` with its subcommand,
   and conversion between syntaxes.
10. **The form 1 specification site.**

**Stage 3: editors.**

11. **graphfmt**: the language server and the VS Code extension.

**Stage 4: query languages.** SPARQL, Cypher and GQL files deserve a
canonical form too. This stage depends on public parsers for these languages;
see [Open](#open).

**Further syntaxes and OWL.** These slices follow stage 2 and have no fixed
place relative to stages 3 and 4.

- **rdf-line-codec**: canonical N-Triples and N-Quads; then TriG in
  rdf-turtle-codec.
- **owl-structural-model**: canonical operand order and axiom sort key.
- **owl-rdf-mapping**: canonical emission mode; reverse-mapping round trip on
  the FIBO corpus.
- **owl-functional-codec**, **owl-xml-codec**, **owl-manchester-codec**: one
  canonical document writer each; the tool gains these targets.
- **rdf-canonical-form**, part 3: RDFC-1.0 refinement for cyclic groups, and
  exact RDFC-1.0 output in the canonical N-Quads writer.
- **rdf-jsonld-codec**: canonical expanded JSON-LD, an ordinary syntax of
  form 1.
- **The RDFLib format** described
  [above](#rdflib-as-an-integration).

## Open

- **Which organisation hosts `graphfmt`.**
- **Reporting findings to other projects.** Nothing further is planned yet.
- **Query-language parsers.** How public parsers for SPARQL, Cypher and GQL
  become available.
- **Smaller layout details of form 1**: whether the final `.` in Turtle looks
  exactly as in the example; which type names the
  node element in RDF/XML when a subject has several; and whether the tool
  ever writes a base IRI.
- **Details of `.namespaces`**: comment lines, the exact pattern dialect, and
  whether an update removes mappings that are no longer used.
- **Conversion with losses**: whether the tool continues after the report or
  asks for an explicit confirmation first.
