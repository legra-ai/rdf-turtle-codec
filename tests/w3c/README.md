# W3C Turtle and TriG test fixtures

The upstream source is [w3c/rdf-tests at 5a757a566e106f930935714f77ed818a96070d16](https://github.com/w3c/rdf-tests/tree/5a757a566e106f930935714f77ed818a96070d16). See the copied [W3C test suite license](LICENSE.md).

Each directory retains its upstream manifest and unmodified action files for the positive and negative syntax case types. RDF 1.1 uses the Turtle and TriG manifests directly. RDF 1.2 uses their syntax subdirectories. The TSV inventory records expectation, action filename and retrieval IRI.

The result snapshot records suite, action filename, expectation, outcome and diagnostic. The harness verifies case totals, runs every case through EOF or reader error and fails if an outcome changes. `tests/w3c_inventory.rs` checks that every
action of a manifest is in an inventory, so that no case is left out unseen.

The `eval` subdirectories preserve the evaluation action and result files
byte for byte. RDF 1.1 evaluation entries come from the same manifests as the
syntax tests. RDF 1.2 uses the evaluation manifests copied under `eval`. Each
inventory records the action filename, result filename and action retrieval IRI.
The evaluation snapshot records the outcome and diagnostic for each case.

Expected results are parsed with the separate `rdf-line-codec` crate. The
test-only comparison uses set semantics and a dataset-wide bijection of blank
nodes, including occurrences inside triple terms. It compares the quads
representable in N-Quads, which cannot express an empty named graph.

For each passing evaluation case the harness also streams the Turtle/TriG
reader events into the corresponding writer and compares the serialized
result against the same reference. Generated output is read with an
unrelated base IRI to expose dependence on the source document location.
