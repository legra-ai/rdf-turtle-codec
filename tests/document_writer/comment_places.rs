//! Comments stay with what they belong to.

use super::support::Document;

/// The document `source` becomes `expected`, which stays as it is.
async fn check(source: &str, expected: &str) {
    let text = Document::read(source).await.form_1().await;
    assert_eq!(text, expected, "from\n{source}");
    let again = Document::read(&text).await.form_1().await;
    assert_eq!(again, text, "a second run changes it");
}

#[tokio::test]
async fn above_a_subject_a_property_and_a_value() {
    check(
        "PREFIX ex: <http://ex.org/>\n\n# about b\nex:b ex:p 1 .\n# about a, line 1\n#   line 2\nex:a\n  \
         # on z\n  ex:z 1 ;\n  ex:p ex:y ,\n    # why x\n    ex:x .\n",
        "PREFIX ex: <http://ex.org/>\n\n# about a, line 1\n#   line 2\nex:a\n    ex:p\n        \
         # why x\n        ex:x ,\n        ex:y ;\n    # on z\n    ex:z 1 ;\n.\n\n# about b\nex:b\n    \
         ex:p 1 ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn at_the_end_of_a_line() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a ex:q 3 , 2 ; # both\n  ex:p 1 . # one\nex:b ex:p 2, # two\n 1 # \
         one\n . # full stop\n",
        "PREFIX ex: <http://ex.org/>\n\nex:a\n    ex:p 1 ; # one\n    ex:q 2 , 3 ; # both\n.\n\nex:b\n    \
         ex:p\n        1 , # one\n        2 ; # two\n    # full stop\n.\n",
    )
    .await;
}

/// A line with only a part of a statement belongs to that part.
#[tokio::test]
async fn at_the_end_of_an_unfinished_line() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a # subject\n ex:p # property\n ex:o # value\n ; # after it\n \
         ex:q [ # node\n ex:r 1 ] .",
        "PREFIX ex: <http://ex.org/>\n\n# subject\nex:a\n    # property\n    ex:p\n        # value\n        \
         # after it\n        ex:o ;\n    ex:q\n        # node\n        [ ex:r 1 ] ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn above_a_type() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a\n # what it is\n a ex:T ;\n ex:p [\n # inside\n a ex:U ; ex:q 1 ] .\n\
         ex:b a ex:T ; # kind\n ex:p 1 .",
        "PREFIX ex: <http://ex.org/>\n\nex:a\n    # what it is\n    a ex:T ;\n    ex:p [\n        # inside\n        a ex:U ;\n        ex:q 1\n    ] ;\n.\n\nex:b a ex:T ; # kind\n    \
         ex:p 1 ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn at_the_end_of_a_block() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a ex:p [ ex:q 1 ;\n # nothing after me in the node\n ] ;\n\
         # nor here\n .\n\n# the end\n\n# really\n",
        "PREFIX ex: <http://ex.org/>\n\nex:a\n    ex:p [\n        ex:q 1\n        # nothing after me in the node\n    ] ;\n    # nor here\n.\n\n# the end\n\n# really\n",
    )
    .await;
}

/// Without a type, every property has a line of its own, also after a
/// comment.
#[tokio::test]
async fn in_a_node_without_a_type() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a ex:p [ # node\n # first\n ex:q 1 ; # one\n # second\n ex:r 2 ] , \
         [ ex:q 3 ; # three\n ex:r 4 ] .",
        "PREFIX ex: <http://ex.org/>\n\nex:a\n    ex:p\n        # node\n        [\n            # first\n            \
         ex:q 1 ; # one\n            # second\n            ex:r 2\n        ] ,\n        [\n            \
         ex:q 3 ; # three\n            ex:r 4\n        ] ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn in_a_list() {
    check(
        "PREFIX ex: <http://ex.org/>\nex:a ex:p ( # open\n 1 # one\n # about two\n 2\n # close\n ) ; # list\n \
         ex:q ( 1 2 ) , ( # empty\n ) .",
        "PREFIX ex: <http://ex.org/>\n\nex:a\n    ex:p\n        # open\n        (\n            1 # one\n            \
         # about two\n            2\n            # close\n        ) ; # list\n    ex:q\n        \
         # empty\n        rdf:nil ,\n        ( 1 2 ) ;\n.\n"
            .replace("rdf:nil", "<http://www.w3.org/1999/02/22-rdf-syntax-ns#nil>")
            .as_str(),
    )
    .await;
}

/// A licence, a heading, and comments on prefixes, one of them not used.
#[tokio::test]
async fn at_the_top() {
    check(
        "# Licence: MIT\n\n# Shop data\n@prefix z: <http://ex.org/z/> . # last\n# not used\n@prefix u: <http://ex.org/u/> .\n\
         # ours\n@prefix a: <http://ex.org/ab/> .\n\n######## Heading ########\n\nz:x a:p 1 .",
        "# Licence: MIT\n\n# Shop data\n\n# not used\n\n# ours\nPREFIX a: <http://ex.org/ab/>\nPREFIX z: <http://ex.org/z/> # last\n\n######## Heading ########\n\nz:x\n    a:p 1 ;\n.\n",
    )
    .await;
}

/// Without a directive, only an empty line tells what is about the document.
#[tokio::test]
async fn above_the_first_subject() {
    check(
        "# the document\n\n# about b\n<urn:b> <urn:p> 1 .\n# about a\n<urn:a> <urn:p> 1 .",
        "# the document\n\n# about a\n<urn:a>\n    <urn:p> 1 ;\n.\n\n# about b\n<urn:b>\n    \
         <urn:p> 1 ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn only_comments() {
    check("  # one\n\n\n  # two\n\n", "# one\n\n# two\n").await;
    check(
        "# one\nPREFIX a: <urn:a> # two\n# three",
        "# one\n\n# two\n\n# three\n",
    )
    .await;
}

/// Everything about a subject comes together, in the order of the source.
#[tokio::test]
async fn blocks_and_repeated_statements_keep_all() {
    check(
        "# 1\n\n# 2\n<urn:a> <urn:p> 1 . # 3\n<urn:b> <urn:p> 1 .\n# 4\n<urn:a>\n# 5\n<urn:p> 1 . # 6\n",
        "# 1\n\n# 2\n# 4\n<urn:a>\n    # 5\n    <urn:p>\n        # 3\n        # 6\n        1 ;\n.\n\n\
         <urn:b>\n    <urn:p> 1 ;\n.\n",
    )
    .await;
}

/// Code that is commented out is text like any other.
#[tokio::test]
async fn the_text_never_changes() {
    check(
        "<urn:a#b> <urn:p> \"# no comment\" , '''\n# nor this''' .\n\n#<urn:c>  <urn:p> \"x\" ;\t \n#\t\
         a <urn:T> .\n#\n#!é \u{1F600}\n<urn:b> <urn:p> 1 .",
        "<urn:a#b>\n    <urn:p>\n        \"\"\"\n# nor this\"\"\" ,\n        \"# no comment\" ;\n.\n\n\
         #<urn:c>  <urn:p> \"x\" ;\t \n#\ta <urn:T> .\n#\n#!é \u{1F600}\n<urn:b>\n    <urn:p> 1 ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn around_annotations_and_triple_terms() {
    check(
        "PREFIX ex: <http://ex.org/>\n# reified\n<< ex:s ex:p # in it\n ex:o ~ ex:r >> ex:q 1 .\n\
         ex:a ex:p 1 ~ ex:m {| # note\n ex:q 2 # two\n |} , 3 ; # after\n ex:z <<( ex:s # term\n ex:p ex:o )>> .",
        "VERSION \"1.2\"\nPREFIX ex: <http://ex.org/>\n\nex:a\n    ex:p\n        1 , # note\n        3 ; # after\n    ex:z <<( ex:s ex:p ex:o )>> ; # term\n.\n\nex:m\n    ex:q 2 ; # two\n    <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( ex:a ex:p 1 )>> ;\n.\n\n# reified\n# in it\nex:r\n    ex:q 1 ;\n    <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( ex:s ex:p ex:o )>> ;\n.\n",
    )
    .await;
}
