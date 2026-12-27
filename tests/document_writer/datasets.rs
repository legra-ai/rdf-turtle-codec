//! Datasets as TriG documents.

use super::{
    dataset::Dataset,
    random_comments::{Random, STATEMENTS},
};

/// The document `source` becomes `expected`, which stays as it is.
async fn check(source: &str, expected: &str) {
    let text = Dataset::read(source).await.form_1().await;
    assert_eq!(text, expected, "from\n{source}");
    let again = Dataset::read(&text).await.form_1().await;
    assert_eq!(again, text, "a second run changes it");
}

#[tokio::test]
async fn the_default_graph_has_no_braces_and_comes_first() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:z { ex:a ex:p [ ex:q 1 ; ex:r 2 ] }\n\
         GRAPH <http://ex.org/b> { ex:b a ex:T . ex:a ex:p 1, 2 }\n{ ex:c ex:p 3 }\nex:d ex:p 4 .",
        "PREFIX ex: <http://ex.org/>\n\nex:c\n    ex:p 3 ;\n.\n\nex:d\n    ex:p 4 ;\n.\n\n\
         GRAPH ex:b {\n    ex:a\n        ex:p 1 , 2 ;\n    .\n\n    ex:b a ex:T ;\n    .\n}\n\n\
         GRAPH ex:z {\n    ex:a\n        ex:p [\n            ex:q 1 ;\n            ex:r 2\n        ] ;\n    .\n}\n",
    )
    .await;
}

#[tokio::test]
async fn an_empty_graph_stays() {
    check(
        "GRAPH <urn:g> {} <urn:a> { }",
        "GRAPH <urn:a> {\n}\n\nGRAPH <urn:g> {\n}\n",
    )
    .await;
}

#[tokio::test]
async fn blocks_with_one_name_become_one() {
    check(
        "<urn:g> { <urn:a> <urn:p> 1 } <urn:g> { <urn:a> <urn:p> 2, 1 }",
        "GRAPH <urn:g> {\n    <urn:a>\n        <urn:p> 1 , 2 ;\n    .\n}\n",
    )
    .await;
}

#[tokio::test]
async fn comments_stay_with_the_graph_or_what_is_in_it() {
    check(
        "# the document\n\nPREFIX ex: <http://ex.org/>\n# about g\nGRAPH ex:g { # opened\n  # about a\n  \
         ex:a ex:p 1 ; # one\n    .\n  # nothing after me\n} # closed\n\n# of the default graph\n\
         ex:a ex:p 1 .\n\n# the end\n",
        "# the document\n\nPREFIX ex: <http://ex.org/>\n\n# of the default graph\nex:a\n    ex:p 1 ;\n.\n\n\
         # about g\nGRAPH ex:g { # opened\n    # about a\n    ex:a\n        ex:p 1 ; # one\n    .\n\n    \
         # nothing after me\n    # closed\n}\n\n# the end\n",
    )
    .await;
}

#[tokio::test]
async fn a_comment_in_an_empty_graph() {
    check("<urn:g> {\n# to do\n}", "GRAPH <urn:g> {\n    # to do\n}\n").await;
}

#[tokio::test]
async fn comments_above_and_in_a_block_of_the_default_graph() {
    check(
        "<urn:g> {}\n# above\n{ # beside\n  # in it\n  <urn:a> <urn:p> 1 .\n}\n",
        "# above\n# beside\n# in it\n<urn:a>\n    <urn:p> 1 ;\n.\n\nGRAPH <urn:g> {\n}\n",
    )
    .await;
}

/// A line in a graph is no longer than any other line.
#[tokio::test]
async fn the_indentation_counts_for_the_length_of_a_line() {
    let values: Vec<_> = (0..12).map(|n| format!("<urn:x:{n:02}>")).collect();
    let outside = format!("<urn:a> <urn:p> {} .", values[..9].join(", "));
    let text = Dataset::read(&format!("{outside} <urn:g> {{ {outside} }}"))
        .await
        .form_1()
        .await;
    let longest = text.lines().map(|line| line.chars().count()).max();
    assert!(longest.unwrap() <= 120, "{text}");
}

/// The graph of a statement is part of what its blank nodes say.
#[tokio::test]
async fn a_blank_node_of_two_graphs_keeps_one_label() {
    let source = "<urn:g> { _:x <urn:p> 1 } _:x { <urn:a> <urn:p> _:x }";
    let text = Dataset::read(source).await.form_1().await;
    let label = &text[text.find("_:").unwrap()..][..19];
    let expected = format!(
        "GRAPH <urn:g> {{\n    {label}\n        <urn:p> 1 ;\n    .\n}}\n\n\
         GRAPH {label} {{\n    <urn:a>\n        <urn:p> {label} ;\n    .\n}}\n"
    );
    assert_eq!(text, expected);
    assert_eq!(Dataset::read(&text).await.form_1().await, text);
}

/// A random document, with a comment in many places.
fn source(random: &mut Random) -> String {
    const NAMES: [&str; 6] = ["", "<urn:g> ", "GRAPH ex:h ", "_:x ", "GRAPH _:g ", "[] "];
    let mut source = String::from("PREFIX ex: <http://ex.org/>\n");
    let statements = |random: &mut Random| {
        let mut text = String::new();
        for at in 0..random.below(3) {
            if random.chance(2) {
                text += &format!("# above {at}\n");
            }
            text += STATEMENTS[random.below(STATEMENTS.len())];
            text += if random.chance(2) {
                " # beside\n"
            } else {
                "\n"
            };
        }
        text
    };
    for _ in 0..random.below(6) {
        if random.chance(3) {
            source += &statements(random);
            continue;
        }
        if random.chance(2) {
            source += "# about the graph\n";
        }
        let name = NAMES[random.below(NAMES.len())];
        source += &format!("{name}{{ # open\n{}", statements(random));
        source += if random.chance(2) {
            "# last\n} # close\n"
        } else {
            "}\n"
        };
    }
    source
}

/// Writing checks that no comment is lost.
#[tokio::test]
async fn a_second_run_changes_nothing() {
    let random = &mut Random(0x5EED);
    for _ in 0..1000 {
        let source = source(random);
        let before = Dataset::read(&source).await;
        let one = before.form_1().await;
        let after = Dataset::read(&one).await;
        assert_eq!(after.size(), before.size(), "from\n{source}\nto\n{one}");
        assert_eq!(after.form_1().await, one, "from\n{source}");
    }
}
