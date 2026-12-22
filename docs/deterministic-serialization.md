# Deterministic serialization

**Status: design decided by the owner (2026-12-21 and 2026-12-22); not yet
implemented. Nothing described under "Proposal" exists yet.** [What is true today](#what-is-true-today) describes the
released writers. [rdf-toolkit, measured](#rdf-toolkit-measured) reports
experiments that were run for this proposal.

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
solved this problem for FIBO. Written by Tony Coates, with Jacobus Geluk and
other EDM Council contributors, it rewrites every ontology file in a fixed,
sorted layout just before each commit, so that a change to an ontology shows
up as a small, readable diff. FIBO has been maintained this way for years,
and the ontology publisher that builds FIBO's releases uses the same
serializer. Everything proposed here builds on it: the sorted subject,
predicate and object order, the ontology header first, the inline form for
blank nodes and the one-statement-per-line layout are all rdf-toolkit's.

**The goal of this proposal is that our stack can do the same job in a way
that is compatible with rdf-toolkit**, so that a project such as FIBO can use
it in rdf-toolkit's place without reformatting a single file. A native,
streaming implementation then adds: no Java runtime to install, a faster
pre-commit hook, bounded memory, a check mode for CI, typed errors, and the
same guarantee for the OWL syntaxes.

A **canonical form** is one fixed way of writing a document, chosen so that
two documents with the same meaning are written as exactly the same bytes.

## The goal as a contract

A canonical writer `W` of a named canonical form promises three things.
Each one is a test.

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
   anonymous node is the block of the named subject that contains it. One
   stated exception: a change to a shared anonymous node also changes the
   lines that refer to it (see [Blank nodes](#blank-nodes)).
3. **Version stability.** For a fixed canonical form version, the bytes do
   not change between releases of the writer. Any change to the bytes is a
   new canonical form version.

Two things the contract does not promise. It does not preserve comments or
the author's own layout: the output is a function of the statements and the
declared prefixes only. And canonical form 1 does not change any value:
lexical forms, language tags and IRIs are written as given
(`"01"^^xsd:integer` stays `01`). The FIBO layout (`--fibo`) applies the
three normalisations that rdf-toolkit applies, and reports each one; see
[The FIBO layout](#the-fibo-layout---fibo).

## What is true today

Audited at these revisions of `main`: rdf-turtle-codec `e3c375f`,
rdf-line-codec `2f2eadd`, rdf-xml-codec `e190f9c`, rdf-jsonld-codec `498a08b`,
owl-functional-codec `632b476`, owl-xml-codec `dc5f915`, owl-manchester-codec
`b72c288`, owl-rdf-mapping `4098a18`, rdf-structural-model `035e229`,
owl-structural-model `d228b0b`.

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
  new label. This is the exact defect the owner described.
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

rdf-toolkit 2.0 was run for this proposal (the jar a FIBO contributor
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

Recorded so that we can decide what a compatible implementation does in each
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

| Topic | rdf-toolkit 2.0 | This proposal |
| --- | --- | --- |
| Runtime | Java 11 or later | One native binary |
| Memory | Whole graph in memory | Bounded: sorter budget plus one statement |
| Order and layout, FIBO's options | As described above | The same bytes (see [Compatibility](#compatibility-with-rdf-toolkit)) |
| Blank nodes that cannot be inline | Duplicated, dropped or exit code 1 | Typed error, or a content-derived label in form 1 |
| Labels and generated prefixes | Ordinals | Derived from content; never ordinals |
| Values | Trimmed and filtered in RDF/XML | Never changed without an explicit option |
| CI | Rewrite and compare by hand | `--check` |
| Stability across releases | Not stated | Contract clause 3, enforced by frozen files |
| OWL syntaxes | Not covered | Canonical axiom and operand order |

## Proposal

This section describes the design as the owner decided it on 2026-12-21 and
2026-12-22. Each rule points to its decision under
[Decisions](#decisions). What is still open is listed under
[Not yet decided](#not-yet-decided).

### Two forms

The tool writes one of two forms (decisions 16 and 17).

- **Canonical form 1** is our own form. It is the default: running the tool
  without options writes form 1 (decision 29). It uses RDF 1.2-style Turtle
  and its own layout rules, defined below. It changes no value.
- **The FIBO layout**, selected with `--fibo`, writes the same bytes as
  rdf-toolkit 2.0 with FIBO's option set. It is the only historical layout we
  support (decision 17). There is no general matrix of rdf-toolkit options.
  It lets a FIBO contributor use our tool in rdf-toolkit's place without
  changing a byte.

Form 1 is not byte-equal to the FIBO layout. A project that moves from
`--fibo` to form 1 makes one reformatting commit, once.

Decision 12 (old versions of our own form are not selectable) stands. The
FIBO layout is a separate, named layout, not an earlier version of form 1.

For the syntaxes rdf-toolkit does not write in real use (N-Triples, N-Quads,
TriG, JSON-LD and the three OWL syntaxes), only form 1 exists.

### The tension: canonical order needs the whole graph, our code streams

To write the first line of a sorted file, a writer must know which statement
sorts first, and that may be the last one it is given. Our standing rule is
that the data never fits in memory.

The decided design is layered (decision 1). An *ordering stage* turns any
input into an *ordered graph*: something that can be scanned in canonical
order and probed for one subject's statements. A *grouping writer* per
syntax consumes an ordered graph. A source that is already ordered skips the
ordering stage and implements the same interface directly. The writer checks
the order as it reads and returns a typed error on the first violation.

Two alternatives were rejected: a separate self-sorting writer per syntax
(each syntax would carry its own sort, and callers that already hold sorted
data would sort again), and a writer that only accepts an ordered stream (it
cannot decide whether a blank node may be written inline).

- It is the shape two crates already converged on independently:
  owl-rdf-mapping's `QuadIndexWriter` → `QuadIndex` and rdf-jsonld-codec's
  `IndexedDataset` with demand-driven probes and a work budget.
- The streaming writers do not change. They stay the fast path and keep
  their present contract: a pure function of the input sequence.
- One ordering stage serves all four RDF writers and both forms. It
  therefore supports two sort orders: form 1's and the FIBO layout's
  (decision 32).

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

**Strings** compare by Unicode code point (decision 20).

**Terms.** IRIs compare by their full text, never by prefixed name: renaming
a prefix must not reorder a file. Literals compare by lexical form, then
language tag (none first), then datatype IRI, then base direction. Triple
terms compare by subject, predicate, object.

**Subjects**, in three tiers (decision 3): ontology headers; all other IRI
subjects by IRI; anonymous subjects that could not be inlined, by content.

**Predicates** inside a subject: rdf-toolkit's eight leading predicates,
frozen in form 1 (decision 4): `rdf:type` (written `a`), `rdfs:subClassOf`,
`rdfs:subPropertyOf`, `owl:sameAs`, `rdfs:label`, `rdfs:comment`,
`owl:onProperty`, `owl:onClass`. Then all others by IRI.

**Objects** inside a predicate (decision 21): first IRIs, then literals,
then inline blank nodes, each group in code point order. There is no list of
preferred types; `rdf:type` values sort like any other IRIs.

**Named graphs** (TriG, N-Quads, JSON-LD): the default graph first, then
graphs by IRI, then graphs named by a blank node.

### Form 1: prefixes

Decided in decisions 19, 36 and 37.

- **Unused prefixes are removed.** A prefix line then changes only when the
  use of a namespace starts or stops.
- **Missing prefixes are filled in.** For a namespace without a prefix the
  tool looks, in this order, and the first match wins:
  1. the file's own prefixes;
  2. the nearest `.namespaces` file, in the file's directory;
  3. `.namespaces` files in parent directories, up to the repository root
     (the nearest directory that holds `.git`, else `/`); a nearer file wins;
  4. the built-in table of the iri-namespace crate.

  There is no personal `~/.namespaces`: the result must not depend on who
  runs the tool.
- **A `.namespaces` file** holds simple lines, `prefix namespace`. Two
  conflicting mappings inside one file are a typed error that names both
  lines. A `.namespaces` file may override a file's own prefixes only
  together with exclusion lines (see the next point), so that vendored data
  keeps its own.
- **`!pattern` lines** in `.namespaces` use gitignore-style patterns,
  relative to the directory of that `.namespaces` file and scoped to it. A
  matching file is skipped completely: the tool does not change a byte of it.
  This is for vendored external datasets.
- **Order of the prefix section.** Prefixes are clustered by label length,
  shortest first, and sorted alphabetically within each length. So the
  three-letter prefixes (`owl`, `rdf`, `xsd`, …) come together, and very long
  prefixes come last. Within a cluster the namespaces line up in one column
  with a single space and no padding.
- **RDF/XML invented prefixes.** In RDF/XML a property must have a prefix.
  When none is found by the lookup above, form 1 derives the label from a
  digest of the namespace IRI, never from a counter (decision 26).

**Base.** Written when the caller supplies one. The library never infers it.

### Form 1: Turtle layout

Form 1 is RDF 1.2-style Turtle (decision 18):

- `PREFIX` and `BASE`, not `@prefix` and `@base`; no header comments.
- A `VERSION "1.2"` line only when the file uses an RDF 1.2 feature
  (decision 18).
- OWL axiom annotations stay `owl:Axiom` nodes; they are not written with
  the `{| … |}` annotation syntax.
- Four spaces per indentation level, in every indented syntax (decision 35).
- A single-line string is always written in double quotes, with `\"` for a
  quote inside it; there is no single-quoted form. A string that contains a
  line break is written with `"""` (decisions 9 and 22).

```turtle
PREFIX ex: <https://example.org/ont/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX skos: <http://www.w3.org/2004/02/skos/core#>

ex:Employee
    a owl:Class ;
    rdfs:subClassOf
        ex:Person ,
        [
            a owl:Restriction ;
            owl:onProperty ex:worksFor ;
            owl:someValuesFrom ex:Organisation ;
        ]
        ;
    rdfs:label "employee"@en ;
    skos:definition """a person who works for an organisation
under a contract of employment"""@en ;
    .
```

`ex` (two letters) comes before the three-letter cluster, and `rdfs` and
`skos` form the four-letter cluster. Adding a predicate never touches a
neighbouring line. Adding a last object to a list also changes the comma of
the line above it; Turtle has no trailing comma. An edit inside a long
definition is an edit to one line.

### The FIBO layout (`--fibo`)

The FIBO layout follows the rules observed under
[Rules, as observed](#rules-as-observed): UTF-16 string order,
rdf-toolkit's object order with its three preferred types, `@prefix`, every
declared prefix, tabs, the `# baseURI:` header, single quotes for a string
with `"` but no `'`. Beyond that:

- **DTD entities are on** in RDF/XML, as FIBO's hook asks with
  `--use-dtd-subset` (decision 23). Form 1 keeps them off.
- **A blank node that cannot be written inline** (referenced twice, or part
  of a cycle) is refused with a typed error that names the node. There is no
  option to duplicate it (decision 24).
- **Literals.** The FIBO layout applies rdf-toolkit's three literal
  normalisations: trimming white space, carriage return to line feed, and an
  upper-case language region. It reports each changed literal on standard
  error, so a mixed team still gets equal bytes (decision 25). Form 1 changes
  no literal. A scan of a local FIBO clone (commit `2d73435a4`) found 0 of
  49,134 literals affected.

Acceptance test: each of the 291 FIBO files is reproduced byte for byte as
RDF/XML, and each matches rdf-toolkit's own Turtle output byte for byte.

**How hard is exact byte compatibility?** Honest estimate; nothing has been
ported yet.

| Behaviour | Depends on | Difficulty |
| --- | --- | --- |
| String order | Java `String.compareTo` (UTF-16 code units) | Easy. Compare UTF-16 code units; for byte sort keys, encode supplementary characters as surrogate pairs. |
| Subject, predicate, object order; preferred types; leading predicates | rdf-toolkit's own comparators, about 900 lines | Moderate. A faithful port, checked against the corpus. |
| Blank-node content order in inline mode | Recursive comparators with an exclusion list | Moderate to hard: the part most likely to hide a surprise. FIBO exercises it widely, which makes the corpus a strong test. |
| RDF/XML bytes | rdf-toolkit's own indenting XML writer and Apache Commons Text `escapeXml10` | Moderate. All fixed rules: escapes, entity references, the tab-only separator line, no final line end. |
| Turtle bytes | rdf-toolkit's own writer | Easy to moderate. |
| Reading FIBO's files the same way | RDF4J's RDF/XML parser: DTD entities, `xml:base`, collections, language-tag normalisation | Our reader already expands local entities and reads collections; tag normalisation is the one RDF4J behaviour to match (instability 9). |
| Generated prefix numbering, labelled-mode ties | Java `HashSet` iteration order, parser labels | Not reproducible in any sensible way, and not needed: outside FIBO's option set. |

The promise is limited to **files that are already in rdf-toolkit form**.
That removes every case in which rdf-toolkit changes data and every case
that depends on Java internals. What remains is deterministic and specified
by about 3,400 lines of Java that we can read. The risk is in details nobody
wrote down; the mitigation is the two golden corpora plus a differential
test that feeds generated ontologies to both programs.

### Blank nodes

This is the hard part. A blank node has no name, so its place in the order
and its label must come from what it says.

**Step 1: write no label at all where the syntax allows it.** This is
rdf-toolkit's inline mode, used by both forms.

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
a *content digest*, a BLAKE3 hash (decision 7) of its complete canonical
closure in which every nested blank node is represented by its own digest.
For the FIBO layout the resulting order must equal rdf-toolkit's recursive
comparison on the corpus; if a bounded key cannot reproduce it, the
comparison is done by probing both nodes instead.

**Step 3: label what cannot be inlined** (form 1 only; the FIBO layout
returns a typed error). A node that is referenced twice or more, that names
a graph, that occurs inside a triple term, or that an OWL syntax must name
gets the label `_:c` plus the first 16 hex digits of its content digest
(decisions 5 and 7). Two distinct nodes with the same digest are numbered by
the canonical position of their first reference.

**Cycles.** A group of blank nodes that refer to each other in a cycle gets
the RDFC-1.0 refinement, for that group only, under a typed work budget
(decision 5). When the budget runs out, or before the refinement exists, the
writer returns a typed error (decision 8). It never falls back to input
labels and never drops or duplicates a statement. OWL 2 DL does not allow
such cycles. Exact RDFC-1.0 output is offered separately, as a mode of the
canonical N-Quads writer, for callers who need signatures.

**Author-chosen labels.** A library option keeps the input labels of
anonymous individuals (decision 6). Its documentation says that order
independence then holds only for equal labels.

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

### Which layer owns what

| Layer | Owns |
| --- | --- |
| rdf-structural-model | The canonical term order as a pure, versioned comparison and a byte sort key, for both form 1 and the FIBO layout. No I/O, as today. The existing `Ord` is unchanged: stores may rely on it. |
| `rdf-canonical-form` (new crate, decision 28) | The ordered-graph interface (scan in order, probe one subject), the ordering stage on sort-governor with both sort orders, the order check for pre-ordered sources, and the blank-node analysis with its work budget. Shared by all RDF writers. Its README explains how it differs from W3C RDF Dataset Canonicalization (RDFC-1.0): it defines a readable document order and layout input for diffs, not a canonical labelling for signatures. |
| Each RDF codec | A canonical document writer for its syntax: grouping, abbreviation and layout only, with the form as a parameter. |
| owl-structural-model | The canonical order of operands inside set-valued constructs and a canonical sort key for axioms. **Neither exists today.** Ordered constructs keep their order. |
| Each OWL codec | A canonical document writer: prefixes, header, imports sorted, ontology annotations sorted, declarations by entity kind and IRI, then axioms. |
| owl-rdf-mapping | A canonical emission mode: operands put in canonical order before an axiom is mapped. Its index moves onto the shared ordering stage later (decision 15). |
| `rdf-formatter` (the tool) | Files, options, `.namespaces`, the git hook, exit codes. The only place with a `main`. |

Canonical axiom order for the OWL syntaxes: axioms are grouped by their
*primary entity* (the entity whose Manchester frame the axiom belongs to;
the Manchester writer already computes it, `src/writer/placement.rs`),
entities by IRI; inside an entity by axiom kind in the order of the OWL 2
structural specification, then by operands. Axioms without a named primary
entity come last.

### RDF/XML

RDF/XML is the format FIBO keeps in git. What our writer has to gain, for
both forms:

- namespace declarations on the root only (today's writer redeclares
  `xmlns:n` on every node), and the optional DTD entity block (off in form
  1, on under `--fibo`; decisions 10 and 23);
- typed node elements chosen from all the types of a subject (decision 11);
- nested node elements for inline blank nodes, `rdf:parseType="Collection"`,
  and the nested `rdf:first` / `rdf:rest` form for lists with literal
  members;
- property elements only, one per line.

The current writer supports none of these, so this is the largest of the
syntax slices.

Form 1 in RDF/XML uses four-space indentation, form 1's ordering and
prefix rules, `rdf:nodeID` with a content-derived label for a shared node,
literals exactly as given, and a typed error for a character XML 1.0 cannot
carry. The FIBO layout keeps tabs and rdf-toolkit's exact bytes.

### The tool

The tool, its repository, its crate and its binary are all named
`rdf-formatter` (decision 27). rdf-toolkit's entry point is the class
`RdfFormatter`, so the name is already familiar to its users.

- **One static binary**, installed with `cargo install`, from release
  archives for Linux, macOS and Windows, or by a package manager. No Java.
- **No options means form 1** (decision 29). `--fibo` selects the FIBO
  layout. Until form 1 is implemented, running without `--fibo` is a typed
  error that says so. Form 1 must be settled before the first public
  release.
- **No style or data-changing options** (decision 30). There is one layout
  per form. rdf-toolkit's other options (labelled mode, `--indent`,
  `--line-end`, comments, `--string-data-typing`, IRI replacement,
  `--suppress-named-individuals`, and the like) are not offered. Passing one
  is a typed error that names it; none is silently ignored. Options to
  select input and output files, syntaxes and directories stay. JSON-LD
  stays planned, as an ordinary syntax of form 1.
- **`--check`** writes nothing and exits with code 1 if any file would
  change, listing the files. Several files are rewritten in one process.
- **A pre-commit hook** that rewrites the staged `.rdf` and `.ttl` files in
  place and stages them again. It needs no `JAVA_HOME` and starts one process
  for all staged files. For FIBO it runs with `--fibo`.
- **Exit codes** (decision 31), each with a typed error on standard error:

  | Code | Meaning |
  | --- | --- |
  | 0 | Success |
  | 1 | `--check` found files that would change |
  | 2 | Usage error |
  | 3 | The input does not parse (file, line, column) |
  | 4 | The graph cannot be written in the requested form, for example a shared blank node under `--fibo`; names the node or statement |
  | 5 | I/O error |
  | 6 | A work or memory budget was exhausted |

  With several files, every file is processed and every failure is reported.
  The exit code is the code of the first real failure; 1 is returned only
  when nothing failed. A target file is replaced atomically and only on
  success; no partial file is left.
- **Speed target**: see [Baseline timing](#baseline-timing).

All library code stays asynchronous and streaming with bounded memory. The
binary is the boundary: it owns the runtime, the scratch directory and the
budgets.

No repository has been created yet.

### Migration for a project like FIBO

Form 1 is built first; the FIBO layout follows (decision 32). For FIBO the
path is:

1. **Prove it.** Publish the corpus result: every FIBO file reproduced byte
   for byte under `--fibo`, in RDF/XML and Turtle, with the timing table.
2. **Run in parallel.** A contributor installs `rdf-formatter` and swaps the
   hook for one that runs `rdf-formatter --fibo`. Because the bytes are
   equal, contributors with either tool can work on the same branch.
   Nothing changes in the repository.
3. **Add a check.** FIBO's CI runs `rdf-formatter --fibo --check` on pull
   requests. Today nothing verifies that a contributor's hook ran.
4. **Switch the documentation.** The hook and install instructions point to
   `rdf-formatter`; rdf-toolkit stays documented as the compatible
   alternative.
5. **Optionally move to form 1** once every contributor has switched. This
   is one reformatting commit: form 1 differs in layout from the FIBO
   layout.

**Upstream, done so far** (decisions 33 and 34):

- FIBO's `CONTRIBUTING.md` links to the hook at a URL that returns 404,
  because the file is on rdf-toolkit's `develop` branch. The fix is sent:
  [edmcouncil/fibo#2271](https://github.com/edmcouncil/fibo/issues/2271)
  and [edmcouncil/fibo#2272](https://github.com/edmcouncil/fibo/pull/2272).
  The issue mentions that a compatible formatter is coming.
- The findings under
  [Where the output is not stable, or not faithful](#where-the-output-is-not-stable-or-not-faithful)
  were re-tested against the latest rdf-toolkit 2.0 build and filed as
  [edmcouncil/rdf-toolkit#88](https://github.com/edmcouncil/rdf-toolkit/issues/88)
  to [#92](https://github.com/edmcouncil/rdf-toolkit/issues/92), plus a
  comment on [#76](https://github.com/edmcouncil/rdf-toolkit/issues/76). The
  shared-node case ([#57](https://github.com/edmcouncil/rdf-toolkit/issues/57))
  and the language-tag case
  ([#75](https://github.com/edmcouncil/rdf-toolkit/issues/75)) were already
  known upstream and were not filed again.

**Upstream, later:** the full migration proposal, with a hook script and a
CI workflow, once the FIBO corpus result is public. The same binary can
also serve ontology-publisher for its RDF/XML and Turtle conversions.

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
   forms.
6. **Shuffle.** A random permutation of the statements and a random renaming
   of the blank nodes give identical bytes. For the OWL writers: a random
   permutation of axioms and of the operands of every set-valued construct.
7. **Locality.** Add or remove one random statement; every changed line lies
   inside the block of that statement's named subject.
8. **Frozen bytes.** A committed corpus with its expected output per form.
   A change to any byte fails the build until the form version is raised.
9. **Bounded memory.** Canonicalise a generated graph several times larger
   than the sorter budget under a memory cap.
10. **Reverse mapping.** Axioms → canonical Turtle and RDF/XML → read →
    reverse mapping gives the same set of axioms.
11. **No silent change.** Each of the nine rdf-toolkit cases has a test that
    expects the documented typed error or report.
12. **`.namespaces`.** Lookup order, conflict errors and `!pattern` skips.
13. **Speed.** The FIBO tree against the baseline, published in the docs.

## Slice plan

Each slice is one pull request, shippable by itself. Form 1 comes first,
then the FIBO layout (decision 32).

1. **owl-profile-validator**: correct the sentence that promises sorted
   output today (done).
2. **rdf-structural-model**: the canonical comparison and byte sort key, for
   both sort orders (form 1: code point order, IRIs before literals before
   blank nodes; FIBO layout: UTF-16 order, rdf-toolkit's object order and
   preferred types), with totality tests. No behaviour change.
3. **rdf-canonical-form** (new crate), part 1: the ordered-graph interface,
   the ordering stage on sort-governor with both orders, the order check;
   ground terms only; bounded-memory test.
4. **rdf-canonical-form**, part 2: blank-node analysis (references, lists,
   content order, content-digest labels) with a typed work budget; cycles
   reported as typed findings.
5. **rdf-turtle-codec**: canonical Turtle document writer, form 1.
6. **rdf-xml-codec**: canonical RDF/XML document writer, form 1.
7. **rdf-formatter** (new repository): command line with form 1 as the
   default, `--check`, exit codes, `.namespaces`, the hook, release binaries.
   Running without a form that exists is a typed error until form 1 lands.
8. **Form 1 specification site** on GraphArch (decision 14). Form 1 is
   settled before the first public release.
9. **rdf-xml-codec**: the FIBO layout, with the FIBO RDF/XML acceptance
   test. Includes whatever the reader needs to read FIBO's files identically.
10. **rdf-turtle-codec**: the FIBO layout, with the FIBO Turtle acceptance
    test.
11. **rdf-formatter**: `--fibo`, timing against the baseline, the
    differential test job.
12. **Upstream**: the migration proposal to FIBO, with evidence.
13. **rdf-line-codec**: canonical N-Triples and N-Quads; then TriG.
14. **owl-structural-model**: canonical operand order and axiom sort key.
15. **owl-rdf-mapping**: canonical emission mode; reverse-mapping round trip
    on the FIBO corpus.
16. **owl-functional-codec**, **owl-xml-codec**, **owl-manchester-codec**:
    one canonical document writer each; the tool gains these targets.
17. **rdf-canonical-form**, part 3: RDFC-1.0 refinement for cyclic groups,
    and exact RDFC-1.0 output in the canonical N-Quads writer.
18. **rdf-jsonld-codec**: canonical expanded JSON-LD.
19. **Docs**: each README states its canonical writer; the validator's
    format pages state the promise again, this time as fact.

## Decisions

All decisions were taken by the owner on 2026-12-21 and 2026-12-22.

### The first fifteen (2026-12-21)

These were the fifteen open questions of the first draft, each decided as
recommended. They stand, except where a later decision says otherwise.

1. **Layering.** An ordering stage plus one grouping writer per syntax, not a
   self-sorting writer per syntax.
2. **Where the shared stage lives.** A new crate; rdf-structural-model keeps
   its "no I/O, no graph container" rule. Named in decision 28.
3. **Subject tiers.** Ontology header first, then IRIs, then anonymous
   subjects; no grouping by type.
4. **Leading predicates.** rdf-toolkit's eight, frozen in form version 1.
5. **Blank-node labels.** Content digest, with RDFC-1.0 only for cyclic
   groups.
6. **Author-chosen labels.** An explicit library option keeps the input
   labels of anonymous individuals. The default is content-derived.
7. **Digest.** BLAKE3 for content digests, 16 hex digits in a label; SHA-256
   only inside the exact RDFC-1.0 mode.
8. **Work budget exhausted, or a cyclic group before the refinement
   exists.** A typed error, always.
9. **Long strings.** A literal that contains a line break is written as
   `"""…"""`.
10. **RDF/XML entities.** The DTD subset is supported, off by default. Under
    `--fibo` it is on (decision 23).
11. **RDF/XML typed node elements.** A single type or a type from a
    preferred list, as rdf-toolkit does.
12. **Old form versions.** Earlier versions of our canonical form are not
    selectable. The FIBO layout is not one of them (decision 17).
13. **Marker in the output.** None. (The `VERSION "1.2"` line of decision
    18 is RDF syntax, not a form marker.)
14. **Publication.** Form version 1 is published as a GraphArch
    specification site, with this page reduced to a guide.
15. **owl-rdf-mapping's index.** Moved onto the shared ordering stage later,
    as its own change, after the mapping's canonical emission mode.

### The nineteen open questions (2026-12-21 and 2026-12-22)

The numbers in brackets are the numbers of the open questions in the
previous version of this page.

16. **[1] Compatibility.** Two forms: our canonical form 1, and a form
    compatible with rdf-toolkit for FIBO, selected by `--fibo`. Both are
    built on our own codec crates.
17. **[2] Only one historical layout.** The FIBO layout is the only one. No
    general rdf-toolkit option set. Decision 12 stands for our own form.
18. **[3] Form 1 syntax.** RDF 1.2-style Turtle with `PREFIX` and `BASE`,
    not rdf-toolkit's layout. `VERSION "1.2"` is written only when the file
    uses an RDF 1.2 feature. OWL axiom annotations stay `owl:Axiom` nodes.
19. **[4] Prefixes.** Unused prefixes are removed; missing ones are filled
    from the iri-namespace table and from `.namespaces` files; the prefix
    section is clustered by label length, then sorted alphabetically.
20. **[5] String order.** Unicode code point order in form 1.
21. **[6] Object order.** IRIs, then literals, then inline blank nodes, each
    in code point order. No preferred types in form 1.
22. **[7] Quotes.** Always double quotes with `\"` escapes; `"""` for
    strings with line breaks. No single-quoted form.
23. **[8] DTD entities.** On under `--fibo`, off otherwise.
24. **[9] Non-inlinable blank nodes under `--fibo`.** A typed error naming
    the node. No duplication option.
25. **[10] Literal normalisation.** `--fibo` applies rdf-toolkit's three
    normalisations and reports each changed literal. Form 1 changes no
    literal.
26. **[11] Invented RDF/XML prefixes.** Derived from a digest of the
    namespace IRI, in form 1. `--fibo` is unaffected.
27. **[12] Name.** Tool, repository, crate and binary: `rdf-formatter`.
28. **[13] Library crate.** `rdf-canonical-form`. Its README explains the
    difference from W3C RDFC-1.0.
29. **[14] Default.** No options means form 1. Until form 1 exists, running
    without `--fibo` is a typed error.
30. **[15] Other rdf-toolkit options.** None. No style options and no
    data-changing options; passing one is a typed error naming it. File,
    syntax and directory selection stay. JSON-LD stays as an ordinary syntax
    of form 1.
31. **[16] Exit codes.** 0 to 6 as listed under [The tool](#the-tool). All
    files are processed, each failure is reported, the exit code is the
    first real failure, and 1 only when nothing failed.
32. **[17] Slice order.** Form 1 first, then the FIBO layout. The shared
    library supports both sort orders.
33. **[18] Upstream timing.** The FIBO `CONTRIBUTING.md` link fix is sent
    now (edmcouncil/fibo #2271 and #2272); the issue mentions the coming
    formatter. The full proposal follows the public corpus result.
34. **[19] rdf-toolkit findings.** Filed as edmcouncil/rdf-toolkit #88 to
    #92 and a comment on #76, after the owner read the drafts. #57 and #75
    already covered two cases.

### Final details (2026-12-22)

35. **Indentation.** Four spaces in form 1, in every indented syntax.
    `--fibo` keeps tabs.
36. **`.namespaces` lookup.** The file's own prefixes, then the nearest
    `.namespaces`, then parent directories up to the repository root (nearer
    wins), then the iri-namespace table. No personal `~/.namespaces`.
    Conflicting mappings in one file are a typed error naming both lines.
    `.namespaces` may override a file's own prefixes only together with
    `!pattern` lines.
37. **`!pattern`.** Gitignore-style, relative to and scoped to its
    directory. A matching file is skipped completely.

## Not yet decided

These points were not put to the owner as questions. The text above either
leaves them open or shows a proposal.

- **Turtle object-list and terminator layout in form 1.** The example puts
  each object of a multi-object list on its own line, ends every predicate
  with ` ;` and puts the final `.` on its own line, as rdf-toolkit does. Only
  the indentation (four spaces) and the syntax style (RDF 1.2) were decided.
- **Typed node elements in form 1 RDF/XML.** Decision 11 keeps a preferred
  list for choosing the node element. Decision 21 removed preferred types
  from object order in form 1. Whether form 1 still uses that list for the
  node element, and which types it holds, is not confirmed.
- **Base IRI in form 1.** The library writes a base only when given one.
  Whether the tool infers it (as rdf-toolkit's `--infer-base-iri` does) or
  never writes one is open. Decision 30 rules out extra options.
- **Exposure of library options in the tool.** Author-chosen labels
  (decision 6) and DTD entities in form 1 (decision 10) exist in the
  library. Decision 30 suggests the tool offers neither; this is not
  confirmed.
- **The `.namespaces` file format in detail:** comment lines, blank lines,
  and the exact gitignore pattern dialect.
