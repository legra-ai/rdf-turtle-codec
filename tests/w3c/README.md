# W3C Turtle and TriG syntax test fixtures

The upstream source is [w3c/rdf-tests at 5a757a566e106f930935714f77ed818a96070d16](https://github.com/w3c/rdf-tests/tree/5a757a566e106f930935714f77ed818a96070d16). See the copied [W3C test suite license](LICENSE.md).

Each directory retains its upstream manifest and unmodified action files for the positive and negative syntax case types. RDF 1.1 uses the Turtle and TriG manifests directly. RDF 1.2 uses their syntax subdirectories. The TSV inventory records expectation, action filename and retrieval IRI. Evaluation cases and their expected graph files remain outside this syntax-only selection.

The result snapshot records suite, action filename, expectation, outcome and diagnostic. The harness verifies case totals, runs every case through EOF or reader error and fails if an outcome changes.
