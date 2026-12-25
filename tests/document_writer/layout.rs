//! The layout, rule by rule.

use super::support::Document;

const PREFIXES: &str = "\
PREFIX ex: <http://example.org/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
";

/// The document for `source`, without its prefixes.
async fn body(source: &str) -> String {
    let text = Document::read(&format!("{PREFIXES}{source}"))
        .await
        .form_1()
        .await;
    let (_, body) = text.split_once("\n\n").unwrap_or(("", &text));
    body.to_owned()
}

/// `text` is the form of itself.
async fn is_form_1(text: &str) {
    assert_eq!(body(text).await, text);
}

#[tokio::test]
async fn the_example_of_the_design() {
    let expected = "\
PREFIX ex: <http://example.org/>
PREFIX owl: <http://www.w3.org/2002/07/owl#>
PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#>

ex:Account a ex:Reviewed , owl:Class ;
    rdfs:subClassOf
        ex:Agreement ,
        [ a owl:Restriction ;
            owl:onProperty ex:hasHolder ;
            owl:someValuesFrom ex:Party
        ] ;
    rdfs:label \"account\"@en , \"rekening\"@nl ;
    owl:disjointWith ex:Person , ex:Place ;
.
";
    let source = format!(
        "{PREFIXES}ex:Account rdfs:label 'rekening'@nl, 'account'@en ; a ex:Reviewed ; a owl:Class ;
         owl:disjointWith ex:Place, ex:Person ; rdfs:subClassOf
         [ owl:someValuesFrom ex:Party ; owl:onProperty ex:hasHolder ; a owl:Restriction ],
         ex:Agreement ."
    );
    let written = Document::read(&source).await.form_1().await;
    assert_eq!(written, expected);
}

/// 120 columns with the separator fit, and 121 do not.
#[tokio::test]
async fn several_values_stay_on_a_line_of_120_columns() {
    // Four columns, a verb of four and its space, and ` , ` and ` ;`.
    let long = "é".repeat(120 - 4 - 5 - 3 - 2 - 5 - 2);
    let fits = format!("ex:a\n    ex:p \"abc\" , \"{long}\" ;\n.\n");
    assert_eq!(fits.lines().nth(1).unwrap().chars().count(), 120);
    is_form_1(&fits).await;
    is_form_1(&format!(
        "ex:a\n    ex:p\n        \"abc\" ,\n        \"{long}e\" ;\n.\n"
    ))
    .await;
    // A single value does not move, however long.
    is_form_1(&format!("ex:a\n    ex:p \"{long}{long}\" ;\n.\n")).await;
}

#[tokio::test]
async fn types_follow_the_same_rule() {
    let class = |n: usize| format!("ex:Class-with-a-rather-long-name-{n}");
    is_form_1(&format!("ex:a a {} , {} ;\n.\n", class(1), class(2))).await;
    is_form_1(&format!(
        "ex:a a\n        {} ,\n        {} ,\n        {} ,\n        {} ;\n    ex:p 1 ;\n.\n",
        class(1),
        class(2),
        class(3),
        class(4)
    ))
    .await;
}

#[tokio::test]
async fn lists_are_on_one_line_or_on_one_per_member() {
    is_form_1("ex:a\n    ex:p ( ex:b \"c\" 1 [ ex:q ex:r ] ( ex:d ) ) ;\n    ex:q () ;\n.\n").await;
    let members: Vec<_> = (0..12).map(|n| format!("ex:member-{n}")).collect();
    is_form_1(&format!(
        "ex:a\n    ex:p (\n        {}\n    ) ;\n.\n",
        members.join("\n        ")
    ))
    .await;
    is_form_1(
        "ex:a\n    ex:p (\n        [ a ex:B ;\n            ex:q 1\n        ]\n        ex:c\n    ) ;\n.\n",
    )
    .await;
}

/// It is a list wherever Turtle has lists, and a name elsewhere.
#[tokio::test]
async fn an_empty_list_has_only_its_parentheses() {
    let source = "PREFIX ex: <http://example.org/>
PREFIX r: <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
ex:a ex:p r:nil , ( r:nil () ) ; ex:q [ ex:p r:nil ] .";
    let expected = "PREFIX ex: <http://example.org/>

ex:a
    ex:p () , ( () () ) ;
    ex:q [ ex:p () ] ;
.
";
    let text = Document::read(source).await.form_1().await;
    assert_eq!(text, expected);
    let again = Document::read(&text).await.form_1().await;
    assert_eq!(again, expected);

    is_form_1("ex:a\n    ex:p <<( ex:b ex:q rdf:nil )>> ;\n.\n\nrdf:nil\n    rdf:nil () ;\n.\n")
        .await;
}

#[tokio::test]
async fn blank_nodes() {
    is_form_1(
        "ex:a\n    ex:p [ a ex:B ;\n        ex:q [ ex:r 1 , 2 ] ;\n        ex:r []\n    ] ;\n.\n\
         \n[]\n    ex:p 1 ;\n.\n",
    )
    .await;
    let text = body("ex:a ex:p _:x . ex:b ex:p _:x . _:x a ex:C ; ex:p _:x .").await;
    let label = &text[text.find("_:").unwrap()..][..19];
    assert_eq!(
        text,
        format!(
            "ex:a\n    ex:p {label} ;\n.\n\nex:b\n    ex:p {label} ;\n.\n\n\
             {label} a ex:C ;\n    ex:p {label} ;\n.\n"
        )
    );
}

#[tokio::test]
async fn only_a_type_follows_the_bracket_of_a_node_over_several_lines() {
    // In a node, in several values, and in a list.
    is_form_1(
        "ex:a\n    ex:p [\n        ex:q 1 ;\n        ex:r [\n            ex:q 2 ;\n            \
         ex:r 3\n        ]\n    ] ;\n.\n",
    )
    .await;
    is_form_1(
        "ex:a\n    ex:p\n        ex:b ,\n        [\n            ex:q 1 ;\n            ex:r 2\n        \
         ] ;\n.\n",
    )
    .await;
    is_form_1(
        "ex:a\n    ex:p (\n        [\n            ex:q 1 ;\n            ex:r 2\n        ]\n        \
         ex:c\n    ) ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn a_node_with_one_property_opens_up_beyond_120_columns() {
    // "    ex:p [ ex:q "…" ] ;" has 22 columns around the text.
    let fits = "x".repeat(120 - 22);
    is_form_1(&format!("ex:a\n    ex:p [ ex:q \"{fits}\" ] ;\n.\n")).await;
    is_form_1(&format!(
        "ex:a\n    ex:p [\n        ex:q \"{fits}x\"\n    ] ;\n.\n"
    ))
    .await;
}

#[tokio::test]
async fn literals_keep_their_text() {
    is_form_1(
        "ex:a\n    ex:p +1 , .5 , 01 , \"1.\"^^xsd:decimal , 1e0 , \"TRUE\"^^xsd:boolean , true ;\n.\n",
    )
    .await;
    is_form_1("ex:a\n    ex:p \"\"\"one \"two\"\nthree\\\"\"\"\" ;\n.\n").await;
    is_form_1(
        "ex:a\n    ex:p\n        \"\"\"one\ntwo\"\"\"@en ,\n        \"tab\\tand \\\"quote\\\"\" ;\n.\n",
    )
    .await;
}

#[tokio::test]
async fn rdf_1_2_is_announced_when_it_is_used() {
    let source = "<urn:a> <urn:p> <urn:b> .";
    let plain = Document::read(source).await.form_1().await;
    assert_eq!(plain, "<urn:a>\n    <urn:p> <urn:b> ;\n.\n");
    let source = "<urn:a> <urn:p> <urn:b> {| <urn:q> 'x'@ar--rtl |} .";
    let text = Document::read(source).await.form_1().await;
    assert_eq!(
        text,
        "VERSION \"1.2\"\n\n<urn:a>\n    <urn:p> <urn:b> ;\n.\n\n[]\n    \
         <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( <urn:a> <urn:p> <urn:b> )>> ;\n    \
         <urn:q> \"x\"@ar--rtl ;\n.\n"
    );
}

#[tokio::test]
async fn an_empty_graph_is_an_empty_document() {
    let document = Document::read(PREFIXES).await;
    assert_eq!(document.form_1().await, "");
}

/// A list in parentheses does not use the prefix of `rdf:first`, and a name
/// that Turtle would have to escape is not a name.
#[tokio::test]
async fn only_prefixes_that_the_text_uses_are_declared() {
    let expected = "\
PREFIX owl: <http://www.w3.org/2002/07/owl#>

<urn:x>
    owl:oneOf ( <http://example.org/a,b> ) ;
.
";
    let source = format!("{PREFIXES}<urn:x> owl:oneOf ( <http://example.org/a,b> ) .");
    let written = Document::read(&source).await.form_1().await;
    assert_eq!(written, expected);
}
