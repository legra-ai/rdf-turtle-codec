//! Blank nodes that say nearly the same get labels that do not depend on the
//! source.

use super::support::Document;

/// One graph, as subject, property and object.
type Statements = [(&'static str, &'static str, &'static str)];

/// `statements` in another order and with other labels, for each `turn`.
fn source(statements: &Statements, turn: usize) -> String {
    let count = statements.len();
    // Every step has no divisor in common with 9 or 6, the two sizes.
    let step = [1, 5, 7, 11, 13][turn % 5];
    let label = |name: &str| {
        // Labels sort in another order every time.
        let place: usize = name.bytes().map(usize::from).sum();
        format!("_:b{}{name}", (place * step + turn) % 10)
    };
    (0..count)
        .map(|at| statements[(at * step + turn) % count])
        .map(|(s, p, o)| format!("{} <urn:p{p}> {} .\n", label(s), label(o)))
        .collect()
}

/// Every parent refers to nodes that say nothing, and only which of them are
/// shared tells the parents apart.
#[tokio::test]
async fn labels_do_not_depend_on_the_source() {
    let three: &Statements = &[
        ("parent0", "0", "leaf3"),
        ("parent0", "1", "leaf1"),
        ("parent0", "2", "leaf3"),
        ("parent1", "0", "leaf2"),
        ("parent1", "1", "leaf3"),
        ("parent1", "2", "leaf3"),
        ("parent2", "0", "leaf3"),
        ("parent2", "1", "leaf4"),
        ("parent2", "2", "leaf3"),
    ];
    let two: &Statements = &[
        ("parent0", "0", "leaf0"),
        ("parent0", "1", "leaf3"),
        ("parent0", "2", "leaf0"),
        ("parent1", "0", "leaf1"),
        ("parent1", "1", "leaf1"),
        ("parent1", "2", "leaf1"),
    ];
    let small: &Statements = &[
        ("h", "1", "x"),
        ("h", "2", "y"),
        ("h", "3", "x"),
        ("i", "1", "z"),
        ("i", "2", "x"),
        ("i", "3", "w"),
    ];
    for (name, statements) in [("three", three), ("two", two), ("small", small)] {
        let mut texts = Vec::new();
        for turn in 0..45 {
            let document = Document::read(&source(statements, turn)).await;
            assert_eq!(document.triples.len(), statements.len());
            texts.push(document.form_1().await);
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 1, "{name}:\n{}", texts.join("\n---\n"));
    }
}
