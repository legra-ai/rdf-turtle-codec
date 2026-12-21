# Deterministic serialization

**Status: draft proposal for review. Nothing described under "Proposal" is
implemented.** The section [What is true today](#what-is-true-today) describes
the released writers.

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

The EDM Council [rdf-toolkit](https://github.com/edmcouncil/rdf-toolkit)
solved this for FIBO by rewriting every file in a fixed, sorted layout before
each commit. We want the same property built into our own writers, without
the limits of that tool: it loads the whole file into memory, and its
generated names still shift in some cases.

A **canonical form** is one fixed way of writing a document, chosen so that
two documents with the same meaning are written as exactly the same bytes.

## The goal as a contract

A canonical writer `W` of canonical form version `v` promises three things.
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
   anonymous node is the block of the named subject that contains it. Two
   stated exceptions: the first use or last use of a prefix adds or removes
   one prefix line, and a change to a shared anonymous node also changes the
   lines that refer to it (see [Blank nodes](#blank-nodes)).
3. **Version stability.** For a fixed canonical form version, the bytes do
   not change between releases of the writer. Any change to the bytes is a
   new canonical form version.

Two things the contract does not promise. It does not preserve comments or
the author's own layout: the output is a function of the statements only. It
does not change any value: lexical forms, language tags and IRIs are written
as given (`"01"^^xsd:integer` stays `01`).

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

## What rdf-toolkit guarantees

From its
[README](https://github.com/edmcouncil/rdf-toolkit/blob/develop/README.md)
("Serialisation Algorithm Explained") and its writer sources on the `develop`
branch:

| Topic | rdf-toolkit | This proposal |
| --- | --- | --- |
| Memory | Whole graph in memory | Bounded: sorter budget plus one statement |
| Prefixes | All declared namespaces, sorted by prefix; adds `rdf`, `rdfs`, `owl`, `xs`; invents `zzzns0001`, … for predicates without a prefix (`SortedRdfWriter.java:397-412`) | Only prefixes in use, sorted by label; never invents a counter-based label |
| Subjects | Ontology subjects first, then IRIs by string, then blank nodes (`SortedRdfWriter.java:500-540`) | Same three tiers |
| Predicates | Eight first: `rdf:type`, `rdfs:subClassOf`, `rdfs:subPropertyOf`, `owl:sameAs`, `rdfs:label`, `rdfs:comment`, `owl:onProperty`, `owl:onClass`; then sorted (`SortedRdfWriter.java:559-570`) | Same list, frozen as part of form version 1 (open question 4) |
| Objects | Sorted; literals by string, language, datatype; blank nodes last | Same tiers; existing model order inside each tier |
| Blank nodes, default | Sorted by content, with a fall back to the parser's own label when two compare equal (`BNodeComparator.java`); named `blank001`, `blank002`, … by position, so one insertion renames every later node | Never positional |
| Blank nodes, `--inline-blank-nodes` | `[ ]` and `( )` everywhere; documented to fail on any cycle and on some subject-only nodes | Inline where a node is referenced at most once; content-derived label otherwise; typed error, never a silent fallback |
| RDF/XML | Typed node element from a preferred type; optional DTD entities for prefixes; `rdf:parseType="Collection"` | Same conventions, see [RDF/XML](#rdfxml) |
| Turtle layout | One predicate per line ending in ` ;`, the final `.` on its own line (`SortedTurtleWriter.java:320-367`) | Same |
| Stability across releases | Not stated | Contract clause 3, enforced by frozen files |
| OWL syntaxes | None | Canonical axiom and operand order |

So we would match rdf-toolkit on ordering and layout, and exceed it on
memory, on blank-node label stability, on failure behaviour and on the OWL
syntaxes.

## Proposal

### The tension: canonical order needs the whole graph, our code streams

To write the first line of a sorted file, a writer must know which statement
sorts first, and that may be the last one it is given. Our standing rule is
that the data never fits in memory. Three ways to reconcile the two:

**Option 1: a separate canonical document writer that sorts by itself.** The
streaming writer stays as it is. A second writer accepts statements in any
order, sorts them with an external merge sort that spills to storage the
caller provides, then writes. Memory: the sorter's budget `M`, chosen by the
caller, plus one statement. Disk: proportional to the input. Weakness: a
caller that already holds the data in sorted form (a store with an index)
pays for a sort it does not need, and every syntax writer carries its own
copy of the sorting step.

**Option 2: the caller supplies an ordered stream; the writer verifies and
groups.** Memory: one statement and the previous sort key, so constant.
Weakness: order alone is not enough. To write a restriction as an inline
`[ … ]` at the place it is used, the writer must fetch that node's statements
when it meets the reference, and to decide that it *may* inline, it must know
that nothing else refers to the node. A forward-only stream cannot answer
either question. And most callers (a parser, a generator, the OWL mapping)
have no ordered source at all.

**Option 3: both, layered.** An *ordering stage* turns any input into an
*ordered graph*: something that can be scanned in canonical order and probed
for one subject's statements. A *grouping writer* per syntax consumes an
ordered graph. A source that is already ordered skips the ordering stage and
implements the same interface directly; the writer checks the order as it
reads and returns a typed error on the first violation.

**Recommendation: option 3.**

- It is the shape two crates already converged on independently:
  owl-rdf-mapping's `QuadIndexWriter` → `QuadIndex` ("callers plug in their
  own implementation, for example one served straight from subject-clustered
  storage") and rdf-jsonld-codec's `IndexedDataset` with demand-driven
  probes and a work budget.
- The streaming writers do not change. They stay the fast path and keep
  their present contract: a pure function of the input sequence.
- One ordering stage serves all four RDF writers, so the order is defined
  once.

Memory bound of the recommended design, for input of any size:

| Part | Bound |
| --- | --- |
| Ordering stage | The sort-governor budget (one process-wide ceiling shared by all sorts); spill files in the caller's scratch directory |
| Blank-node analysis | The same budget; work proportional to the statements that touch blank nodes |
| Grouping writer | One encoded item (`WriterLimits::item_bytes`), the prefix table (`WriterLimits::prefixes`), one cursor per open nesting level, nesting capped at 32 as today (`src/write.rs:48`) |

The libraries perform no file I/O of their own choosing: the sink stays a
caller-supplied `AsyncWrite`, and spill storage is the caller's
`SorterHandle` with its scratch root.

### Ordering rules

All comparisons are on UTF-8 bytes, which is Unicode code point order. No
locale, no case folding.

**Terms.** IRIs compare by their full text, never by prefixed name: renaming
a prefix must not reorder a file. Literals compare by lexical form, then
datatype IRI, then language tag (case-insensitively, as the model already
does), then base direction. Triple terms compare by subject, predicate,
object.

**Subjects**, in three tiers:

1. Ontology headers: subjects with `rdf:type owl:Ontology`, by IRI. A reader
   sees what the file is before anything else, and owl-rdf-mapping can emit
   the header without a look-ahead.
2. All other IRI subjects, by IRI.
3. Anonymous subjects that could not be inlined, by their content key (see
   below).

We do not group subjects by type (classes, then properties, then
individuals). rdf-toolkit does not either. Changing the type of a subject
would move its whole block.

**Predicates** inside a subject: the eight leading predicates of rdf-toolkit
in its order, with `rdf:type` written as `a`; then all others by IRI.

**Objects** inside a predicate: IRIs, then literals, then triple terms, then
anonymous nodes. Multi-line `[ … ]` blocks therefore come last in an object
list.

**Named graphs** (TriG, N-Quads, JSON-LD): the default graph first, then
graphs by IRI, then graphs named by a blank node.

**Prefixes.** The caller supplies the prefix table; labels are an author's
choice and cannot be derived. The writer emits only the prefixes in use,
sorted by label, in one block at the top. An IRI without a matching prefix is
written in full. Which prefixes are in use is known after the ordering stage,
at a cost of one flag per declared prefix.

**Base.** No base is written unless the caller supplies one. The library
never infers it. A command-line tool may offer "use the ontology IRI as
base", as rdf-toolkit does.

**Turtle layout**, form version 1:

```turtle
PREFIX ex: <https://example.org/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>

ex:Employee
    a owl:Class ;
    rdfs:subClassOf
        ex:Person ,
        [
            a owl:Restriction ;
            owl:onProperty ex:worksFor ;
            owl:someValuesFrom ex:Organisation ;
        ] ;
    rdfs:label "employee"@en ;
    .
```

One predicate per line, each ending in ` ;`, and the final `.` on its own
line: adding a predicate never touches a neighbouring line. An object list
with more than one object puts one object per line; Turtle has no trailing
comma, so adding a last object also changes the comma of the line above it.
A literal that contains a line break is written as a long string
(`"""…"""`), so a change inside a long definition is a change to one line. A
literal is never re-wrapped. Indentation is four spaces, line ends are `\n`,
and the file ends with one `\n`.

### Blank nodes

This is the hard part. A blank node has no name, so its place in the order
and its label must come from what it says.

**Step 1: write no label at all where the syntax allows it.**

- A well-formed list (each cell has exactly one `rdf:first` and one
  `rdf:rest`, nothing else, and one reference) becomes `( … )`.
- A blank node that is the object of exactly one statement becomes an inline
  `[ … ]` at that place.
- A blank node that is never an object (an `owl:AllDisjointClasses` node, an
  `owl:Axiom` annotation node, a negative property assertion) becomes a
  subject-form `[ … ] .` in tier 3.

For an ontology produced by the OWL mapping this covers every structural
blank node: the mapping requires each such node to be the object of at most
one statement. An edit inside an inline node changes lines inside that node
only. This gives the best locality and needs no label.

**Step 2: order anonymous siblings by content.** Two restrictions in one
`rdfs:subClassOf` list need an order. Each blank node gets a *content key*: a
bounded prefix of its own canonical statements (predicates and ground
objects, in canonical order), followed by a *content digest*, a hash of its
complete canonical closure in which every nested blank node is represented by
its own digest. The prefix makes the order readable (restrictions sort by
their property); the digest makes it total. The key has a fixed maximum
size, so it can pass through the sorter.

**Step 3: label what cannot be inlined.** A node that is referenced twice or
more, that names a graph, that occurs inside a triple term, or that any OWL
syntax must name (an anonymous individual has no inline form in functional
syntax, OWL/XML or Manchester syntax) gets the label `_:c` plus the first 16
hex digits of its content digest. Two distinct nodes with the same digest
are numbered by the canonical position of their first reference (`_:c…`,
`_:c…-2`); if they are truly interchangeable, either numbering gives the same
bytes.

The alternative is full **RDF Dataset Canonicalization**
([RDFC-1.0](https://www.w3.org/TR/rdf-canon/), a W3C Recommendation). The
comparison:

| | Inline plus content-digest labels | RDFC-1.0 for all blank nodes |
| --- | --- | --- |
| Label after an unrelated edit | Unchanged | Labels are `c14n0`, `c14n1`, … issued in hash order: one new blank node can renumber many others |
| Label after an edit to the node itself | Changes, at the node and at each reference | Changes, and may renumber others |
| Memory | Bounded; several sort passes | The published algorithm keeps a map from every blank node to its quads in memory |
| Trees and lists (all of OWL) | Linear | Linear, but pays for generality |
| Cycles among blank nodes | Not defined by a plain digest | Handled |
| Worst case | See below | "Poison" graphs take factorial time; needs a work budget |
| Interoperability | Our own form | Bytes other tools can reproduce; needed for signing |

**Recommendation.** Inline first; content-digest labels for the rest; and
for the one case a digest cannot handle, a group of blank nodes that refer to
each other in a cycle, apply the RDFC-1.0 refinement to that group only,
under a typed work budget of the kind owl-profile-validator already uses.
When the budget runs out, the writer returns a typed error. It never falls
back to input labels, because that would break the contract without saying
so. OWL 2 DL does not allow such cycles (anonymous individuals must form a
forest; class expressions are trees), so ontology files do not reach this
path. Offer exact RDFC-1.0 output separately, as a mode of the canonical
N-Quads writer, for callers who need signatures or comparison with other
tools.

**Is a label that changes with content acceptable for diffs?** Yes, with the
exception stated in contract clause 2. A shared node that changes is
rewritten where it is defined and at each place that refers to it: the size
of the diff equals the number of references, and each of those lines did
change in meaning. A positional label is worse: it changes lines that have
nothing to do with the edit. A label-preserving mode (keep the author's
`_:a1`) is the most stable of all but gives up order independence between
two authors; see open question 6.

**Cost.** Unordered input with blank nodes needs three bounded sort passes:
by subject; then the blank-node analysis (in-degree, lists, digests, built
bottom-up); then the final order with blank nodes replaced by their content
keys. Input without blank nodes needs one. A source already in canonical
ground order needs the analysis only for statements that touch blank nodes.

### Which layer owns what

| Layer | Owns |
| --- | --- |
| rdf-structural-model | The canonical term order as a pure, versioned comparison and a byte sort key (tiers, leading predicates, blank content keys as an input). No I/O, as today. The existing `Ord` is unchanged: stores may rely on it. |
| A new small crate (working name `rdf-canonical-form`) | The ordered-graph interface (scan in order, probe one subject), the ordering stage on sort-governor, the order check for pre-ordered sources, and the blank-node analysis with its work budget. Shared by all RDF writers. |
| Each RDF codec | A canonical document writer for its syntax: grouping, abbreviation and layout only. |
| owl-structural-model | The canonical order of operands inside set-valued constructs (`ObjectIntersectionOf`, `ObjectUnionOf`, `ObjectOneOf`, `EquivalentClasses`, `DisjointClasses`, `SameIndividual`, …) and a canonical sort key for axioms. **Neither exists today.** Ordered constructs (property chains, `HasKey` lists, `DataOneOf` as written) keep their order. |
| Each OWL codec | A canonical document writer: prefixes sorted, header, imports sorted, ontology annotations sorted, declarations by entity kind and IRI, then axioms. |
| owl-rdf-mapping | A canonical emission mode: operands put in canonical order before an axiom is mapped, so that the triples are a function of the axiom set. |

Canonical axiom order for the OWL syntaxes: axioms are grouped by their
*primary entity* (the entity whose Manchester frame the axiom belongs to; the
Manchester writer already computes it, `src/writer/placement.rs`), entities
by IRI; inside an entity by axiom kind in the order of the OWL 2 structural
specification, then by operands. Axioms without a named primary entity come
last. Functional syntax and OWL/XML then read entity by entity, and
Manchester syntax gets exactly one frame per entity instead of one per run of
consecutive axioms.

### RDF/XML

RDF/XML is the format FIBO publishes, so it has to be at least as good as
rdf-toolkit's. A diff-friendly canonical RDF/XML needs:

- The XML declaration, then one `rdf:RDF` start tag with one namespace
  declaration per line, sorted by prefix. No namespace declarations on inner
  elements (today's writer redeclares `xmlns:n` on every node).
- A property that has no declared prefix: a root declaration whose label is
  derived from a digest of the namespace IRI, not from a counter.
- One node element per subject, in canonical subject order. A *typed node
  element* (`<owl:Class rdf:about="…">`) when the subject has exactly one
  type, or a type from a short preferred list frozen in the form version
  (rdf-toolkit prefers `owl:NamedIndividual`, `owl:DatatypeProperty`,
  `owl:ObjectProperty` and ignores `owl:Thing`); otherwise
  `rdf:Description`. The remaining types are `rdf:type` property elements.
- One property element per line, in canonical predicate and object order. No
  property attributes: they pack many statements into one long line.
- Blank nodes nested as node elements where they would be inline in Turtle;
  `rdf:parseType="Collection"` for lists whose members are all resources;
  `rdf:nodeID` with the content-derived label for the rest.
- `xml:lang` on each literal that has a language, never inherited.
- Optionally, a DTD internal subset with one entity per prefix and
  `&prefix;local` in attribute values, as rdf-toolkit's `--use-dtd-subset`
  writes and FIBO uses. Off by default: entity declarations are a legacy
  feature and some XML parsers refuse them.

The current writer supports none of nested nodes, collections or root-level
namespace management, so this is the largest of the syntax slices.

### Round-trip and conformance

Canonical writers are additions. The readers and the streaming writers do
not change, so the W3C syntax and evaluation suites keep passing as they do
now. New acceptance tests, per syntax:

1. **Round trip over the W3C suites.** For every positive evaluation test:
   read, write canonically, read again; the result must be isomorphic to the
   first reading, judged by the existing blank-node bijection check, not by
   the canonical writer itself.
2. **Idempotence.** write → read → write gives identical bytes.
3. **Shuffle.** A property test: for a random graph, a random permutation of
   its statements and a random renaming of its blank nodes give identical
   bytes. For the OWL writers: a random permutation of axioms and of the
   operands of every set-valued construct.
4. **Locality.** A property test: add or remove one random statement; every
   changed line lies inside the block of that statement's named subject, plus
   at most one prefix line.
5. **Frozen bytes.** A committed corpus with its expected output for form
   version 1. A change to any byte fails the build until the form version is
   raised.
6. **Bounded memory.** Canonicalise a generated graph several times larger
   than the sorter budget under a memory cap.
7. **Reverse mapping.** For owl-rdf-mapping: axioms → canonical Turtle and
   RDF/XML → read → reverse mapping gives the same set of axioms.
8. **FIBO.** At a pinned FIBO commit: canonicalise every file; check
   idempotence and that the reverse mapping gives the same axioms as the
   published file. Then apply a scripted set of one-axiom changes (add a
   restriction, change a label, annotate an axiom, add a class) to both our
   output and rdf-toolkit's own output of the same file, and compare the
   number of changed lines. Acceptance: ours is never larger. rdf-toolkit
   needs a JVM, so this runs as its own job with a pinned release, and the
   table of results is published in the docs.

## Slice plan

Each slice is one pull request, shippable by itself, in this order.

1. **owl-profile-validator**: correct the sentence that promises sorted
   output today (done alongside this proposal).
2. **rdf-structural-model**: the canonical comparison and byte sort key,
   form version 1, with totality and documentation tests. No behaviour
   change.
3. **rdf-canonical-form** (new crate), part 1: the ordered-graph interface,
   the ordering stage on sort-governor, the order check; ground terms only;
   bounded-memory test.
4. **rdf-canonical-form**, part 2: blank-node analysis (references, lists,
   content digests and keys) with a typed work budget; cyclic groups return a
   typed refusal.
5. **rdf-line-codec**: canonical N-Triples and N-Quads document writer. The
   simplest consumer: it proves order independence end to end (shuffle and
   idempotence tests) before any layout question arises.
6. **rdf-turtle-codec**: canonical Turtle document writer with the layout
   above, long strings, `[ ]` and `( )`; then TriG as a follow-up.
7. **owl-structural-model**: canonical operand order and axiom sort key.
8. **owl-rdf-mapping**: canonical emission mode; reverse-mapping round trip;
   the FIBO harness (Turtle).
9. **rdf-xml-codec**: canonical RDF/XML document writer; FIBO comparison
   against rdf-toolkit.
10. **owl-functional-codec**, **owl-xml-codec**, **owl-manchester-codec**:
    one canonical document writer each.
11. **rdf-canonical-form**, part 3: RDFC-1.0 refinement for cyclic groups,
    and exact RDFC-1.0 output in the canonical N-Quads writer.
12. **rdf-jsonld-codec**: canonical expanded JSON-LD (one node object per
    subject, sorted members).
13. **Docs**: each README states its canonical writer; the validator's
    format pages state the promise again, this time as fact.

## Open questions for the owner

1. **Layering.** Option 3 (ordering stage plus grouping writers) rather than
   a self-sorting writer per syntax? *Recommended: yes.*
2. **Where the shared stage lives.** A new crate, or inside
   rdf-structural-model? *Recommended: a new crate; the model keeps its "no
   I/O, no graph container" rule. The name `rdf-canonical-form` is a
   placeholder.*
3. **Subject tiers.** Ontology header first, then IRIs, then anonymous
   subjects, with no grouping by type? *Recommended: yes.*
4. **Leading predicates.** Adopt rdf-toolkit's eight, frozen in form
   version 1, or only `rdf:type` first? *Recommended: adopt the eight. FIBO
   maintainers already read files in that order and it costs nothing.*
5. **Blank-node labels.** Content digest with RDFC-1.0 only for cyclic
   groups, rather than RDFC-1.0 everywhere? *Recommended: yes; RDFC-1.0
   labels renumber on unrelated edits, which is the defect we are removing.*
6. **Author-chosen labels.** Offer a mode that keeps the input labels of
   anonymous individuals? *Recommended: yes, as an explicit option whose
   documentation says that clause 1 then holds only for equal labels.
   Default: content-derived.*
7. **Digest.** BLAKE3 (already used in owl-rdf-mapping) or SHA-256 (what
   RDFC-1.0 uses)? *Recommended: BLAKE3 for content digests; SHA-256 only
   inside the exact RDFC-1.0 mode. 16 hex digits in a label.*
8. **Work budget exhausted or cyclic group before slice 11.** Typed error,
   or fall back to input labels? *Recommended: typed error, always.*
9. **Long strings.** Write literals that contain a line break as `"""…"""`?
   *Recommended: yes; definitions are where most FIBO edits happen.*
10. **RDF/XML entities.** Support the DTD subset FIBO uses? *Recommended:
    yes, as an option, off by default; the FIBO comparison needs it.*
11. **RDF/XML typed node elements.** Single type or preferred list, as
    rdf-toolkit, rather than always `rdf:Description`? *Recommended: yes;
    it is what FIBO readers expect, and the cost is a three-line diff when a
    second type is added.*
12. **Old form versions.** Keep earlier canonical form versions selectable
    after a new one is published? *Recommended: no. One current version per
    release; a new version is announced as a one-time reformat.*
13. **Marker in the output.** Write a comment naming the canonical form
    version? *Recommended: no. "Is this file canonical?" is answered by
    rewriting it and comparing.*
14. **Publication.** Once agreed, publish canonical form version 1 as a
    GraphArch specification site, with this page reduced to a guide?
    *Recommended: yes.*
15. **Converging owl-rdf-mapping's index.** Its sorted run uses CBOR-encoded
    keys in an arbitrary subject order. Move it onto the shared ordering
    stage later? *Recommended: yes, after slice 8, as its own change; not a
    precondition.*
