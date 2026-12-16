use std::num::NonZeroUsize;
use std::task::Poll;

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, DatasetItem, GraphName, LanguageTag, Literal, Subject, Term,
};
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};
use tokio::io::{AsyncWriteExt, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limits(bytes: usize, prefixes: usize) -> ReadLimits {
    ReadLimits {
        token_bytes: NonZeroUsize::new(bytes).unwrap(),
        prefixes,
    }
}

#[tokio::test]
async fn yields_each_object_from_bounded_turtle_predicate_lists() {
    let text = b"@base <https://example.com/a/> . PREFIX ex: <../v#>\n        ex:s a ex:Kind; ex:p \"line\\nvalue\", <next>.";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 4),
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &GraphName::Default);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 3);
    assert_eq!(
        quads[0].triple().predicate(),
        &iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")
    );
    assert_eq!(
        quads[1].triple().predicate(),
        &iri("https://example.com/v#p")
    );
    assert_eq!(
        quads[1].triple().object(),
        &Term::Literal(Literal::string("line\nvalue"))
    );
    assert_eq!(
        quads[2].triple().object(),
        &Term::Iri(iri("https://example.com/a/next"))
    );
}

#[tokio::test]
async fn retains_named_graph_identity_and_empty_declarations() {
    let text = b"VERSION \"1.2\" GRAPH _:g {} _:g { _:g <urn:p> \"hi\"@en--rtl } {<urn:s> <urn:p> <urn:o>}";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 1),
    );
    let Some(DatasetItem::Graph(graph @ GraphName::BlankNode(_))) =
        reader.next_item().await.unwrap()
    else {
        panic!("expected blank graph")
    };
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected quad")
    };
    assert_eq!(quad.graph(), &graph);
    assert_eq!(
        quad.triple().object(),
        &Term::Literal(Literal::directional(
            "hi",
            LanguageTag::try_new("en".to_owned()).unwrap(),
            BaseDirection::Rtl
        ))
    );
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(GraphName::Default))
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn bounds_prefix_table_and_tokens() {
    let text = b"PREFIX a: <urn:a:> PREFIX b: <urn:b:> a:s a:p a:o.";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(32, 1),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::PrefixLimit { limit: 1 })
    ));
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));

    let (mut input, source) = duplex(64);
    input.write_all(b"<urn:never-closed").await.unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 1),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::TokenLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn fails_closed_on_truncation_and_unsupported_constructs() {
    for (syntax, text) in [
        (Syntax::Turtle, "<urn:s> <urn:p> <urn:o>"),
        (Syntax::Turtle, "GRAPH <urn:g> {}"),
        (Syntax::Turtle, "<urn:s> <urn:p> [ <urn:q> <urn:o> ."),
        (Syntax::Turtle, "<urn:s> <urn:p> \"hi\"@en--rtl."),
        (Syntax::TriG, "<urn:g> { <urn:s> <urn:p> <urn:o> ."),
    ] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            syntax,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(128, 1),
        );
        loop {
            match reader.next_item().await {
                Ok(Some(_)) => {}
                Err(_) => break,
                Ok(None) => panic!("accepted incomplete or unsupported input: {text}"),
            }
        }
    }
}

#[tokio::test]
async fn yields_before_eof_and_cancellation_stops_pending_read() {
    let (mut input, source) = duplex(64);
    input
        .write_all(b"<urn:s> <urn:p> <urn:o>, <urn:")
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    {
        let mut read = std::pin::pin!(reader.next_item());
        std::future::poll_fn(|cx| {
            assert!(read.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
}

#[tokio::test]
async fn trailing_period_does_not_count_against_a_maximum_length_name() {
    let mut reader = TurtleReader::new(
        b"<urn:s> <urn:p> _:123456.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 0),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected a triple");
    };
    let Term::BlankNode(blank) = quad.triple().object() else {
        panic!("expected a blank node");
    };
    assert_eq!(blank.label(), "123456");
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn applies_iri_limit_to_the_rdf_type_keyword() {
    let mut reader = TurtleReader::new(
        b"<urn:s> a <urn:o>.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(8, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::TokenLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn expands_local_names_with_internal_colons() {
    let mut reader = TurtleReader::new(
        b"PREFIX ex: <urn:ex:> ex:s <urn:p> ex:here:there.".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 1),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected a triple");
    };
    assert_eq!(quad.triple().object(), &Term::Iri(iri("urn:ex:here:there")));
}

#[tokio::test]
async fn large_object_list_respects_fixed_read_ahead() {
    let (mut input, source) = duplex(16384);
    let document = format!("<urn:s> <urn:p> {}", "<urn:o>, ".repeat(2400));
    input
        .write_all(&document.as_bytes()[..16384])
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));

    let room = {
        let mut write = std::pin::pin!(input.write(document.as_bytes()));
        std::future::poll_fn(|cx| {
            let Poll::Ready(result) = write.as_mut().poll(cx) else {
                panic!("pull should consume one bounded buffer");
            };
            Poll::Ready(result.unwrap())
        })
        .await
    };
    assert_eq!(room, TurtleReader::<&[u8]>::READ_AHEAD_BYTES);
    let mut write = std::pin::pin!(input.write(b"more"));
    std::future::poll_fn(|cx| {
        assert!(write.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn numeric_and_boolean_shorthand_preserve_lexical_spelling() {
    let cases = [
        ("+001", "integer"),
        ("-.5", "decimal"),
        (".50", "decimal"),
        ("1.e2", "double"),
        (".5E+02", "double"),
        ("-12e3", "double"),
        ("true", "boolean"),
        ("false", "boolean"),
    ];
    for (syntax, version) in [
        (Syntax::Turtle, RdfVersion::V11),
        (Syntax::Turtle, RdfVersion::V12),
        (Syntax::TriG, RdfVersion::V11),
        (Syntax::TriG, RdfVersion::V12),
    ] {
        let objects = cases.map(|(lexical, _)| lexical).join(",");
        let statement = format!("<urn:s> <urn:p> {objects}.");
        let input = match syntax {
            Syntax::Turtle => statement,
            Syntax::TriG => format!("<urn:g> {{ {statement} }}"),
        };
        let mut reader = TurtleReader::new(
            input.as_bytes(),
            syntax,
            version,
            iri("urn:scope"),
            limits(64, 1),
        );
        let graph = match syntax {
            Syntax::Turtle => GraphName::Default,
            Syntax::TriG => {
                let graph = GraphName::Iri(iri("urn:g"));
                assert_eq!(
                    reader.next_item().await.unwrap(),
                    Some(DatasetItem::Graph(graph.clone()))
                );
                graph
            }
        };
        for (lexical, datatype) in cases {
            let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
                panic!("expected quad for {lexical}");
            };
            assert_eq!(quad.graph(), &graph);
            let datatype = iri(&format!("http://www.w3.org/2001/XMLSchema#{datatype}"));
            assert_eq!(
                quad.triple().object(),
                &Term::Literal(Literal::typed(lexical, datatype).unwrap())
            );
        }
        assert_eq!(reader.next_item().await.unwrap(), None);
    }
}

#[tokio::test]
async fn shorthand_distinguishes_terminating_dots_from_numeric_tokens() {
    let text = b"<urn:s> <urn:p> 1.<urn:s> <urn:p> .2.";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 1),
    );
    for (lexical, datatype) in [("1", "integer"), (".2", "decimal")] {
        let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
            panic!("expected quad for {lexical}");
        };
        assert_eq!(
            quad.triple().object(),
            &Term::Literal(
                Literal::typed(
                    lexical,
                    iri(&format!("http://www.w3.org/2001/XMLSchema#{datatype}"))
                )
                .unwrap()
            )
        );
    }
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn rejects_partial_and_malformed_shorthand() {
    for malformed in ["True", "truth", "falsehood", "1e+", "0.5x", "1..", ".e1"] {
        let input = format!("<urn:s> <urn:p> {malformed} .");
        let mut reader = TurtleReader::new(
            input.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(64, 1),
        );
        assert!(
            matches!(reader.next_item().await, Err(ReadError::Syntax(_))),
            "malformed shorthand {malformed}"
        );
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn terminating_period_delivers_without_waiting_for_the_next_byte() {
    let (mut input, source) = duplex(64);
    input.write_all(b"<urn:s> <urn:p> <urn:o> .").await.unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    let mut read = std::pin::pin!(reader.next_item());
    std::future::poll_fn(|cx| {
        assert!(matches!(
            read.as_mut().poll(cx),
            Poll::Ready(Ok(Some(DatasetItem::Quad(_))))
        ));
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn shorthand_respects_token_and_datatype_iri_limits() {
    let digits = format!(".{}", "1".repeat(63));
    for (lexical, limit) in [(digits.as_str(), 63), ("true", 8)] {
        let input = format!("<urn:s> <urn:p> {lexical}.");
        let mut reader = TurtleReader::new(
            input.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(limit, 0),
        );
        assert!(matches!(
            reader.next_item().await,
            Err(ReadError::TokenLimit { limit: found }) if found == limit
        ));
    }

    let input = format!("<urn:s> <urn:p> {digits}.");
    let mut reader = TurtleReader::new(
        input.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn long_strings_decode_multiline_quotes_escapes_and_suffixes() {
    let source = concat!(
        "<urn:s> <urn:p> \"\"\"line\r\n# \"\"pair \\\" \\u00E9\"\"\"@fr, ",
        "'''other\n''pair \\\' \\U0001F642'''^^<urn:datatype>, \"\"\"\"\"\", '' ."
    );
    for (syntax, version) in [
        (Syntax::Turtle, RdfVersion::V11),
        (Syntax::TriG, RdfVersion::V12),
    ] {
        let document = match syntax {
            Syntax::Turtle => source.to_owned(),
            Syntax::TriG => format!("<urn:g> {{ {source} }}"),
        };
        let mut reader = TurtleReader::new(
            document.as_bytes(),
            syntax,
            version,
            iri("urn:scope"),
            limits(128, 0),
        );
        let graph = match syntax {
            Syntax::Turtle => GraphName::Default,
            Syntax::TriG => {
                let graph = GraphName::Iri(iri("urn:g"));
                assert_eq!(
                    reader.next_item().await.unwrap(),
                    Some(DatasetItem::Graph(graph.clone()))
                );
                graph
            }
        };
        let expected = [
            Literal::language_tagged(
                "line\r\n# \"\"pair \" é",
                LanguageTag::try_new("fr".to_owned()).unwrap(),
            ),
            Literal::typed("other\n''pair ' 🙂", iri("urn:datatype")).unwrap(),
            Literal::string(""),
            Literal::string(""),
        ];
        for value in expected {
            let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
                panic!("expected literal quad");
            };
            assert_eq!(quad.triple().object(), &Term::Literal(value));
            assert_eq!(quad.graph(), &graph);
        }
        assert_eq!(reader.next_item().await.unwrap(), None);
    }
}

#[tokio::test]
async fn long_string_budget_counts_payload_but_not_delimiters() {
    let text = b"<urn:s> <urn:p> \"\"\"ab\"\"cdef\"\"\" .";
    for max in [7, 8] {
        let mut reader = TurtleReader::new(
            text.as_slice(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(max, 0),
        );
        if max == 7 {
            assert!(matches!(
                reader.next_item().await,
                Err(ReadError::TokenLimit { limit: 7 })
            ));
        } else {
            assert!(matches!(
                reader.next_item().await.unwrap(),
                Some(DatasetItem::Quad(_))
            ));
            assert_eq!(reader.next_item().await.unwrap(), None);
        }
    }
}

#[tokio::test]
async fn long_quotes_work_across_buffer_boundaries() {
    for offset in [1, 2] {
        let header = "<urn:s> <urn:p> ";
        let position = TurtleReader::<&[u8]>::READ_AHEAD_BYTES - offset;
        let document = format!(
            "{}{header}\"\"\"{}\"\"\".",
            " ".repeat(position - header.len()),
            "x".repeat(TurtleReader::<&[u8]>::READ_AHEAD_BYTES - 3),
        );
        let mut reader = TurtleReader::new(
            document.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(8192, 0),
        );
        assert!(matches!(
            reader.next_item().await.unwrap(),
            Some(DatasetItem::Quad(_))
        ));
        assert_eq!(reader.next_item().await.unwrap(), None);
    }
}

#[tokio::test]
async fn refuses_truncated_long_strings_and_long_version_strings() {
    for text in [
        "<urn:s> <urn:p> '''unterminated ''",
        "<urn:s> <urn:p> \"one\ntwo\".",
        "VERSION \"\"\"1.2\"\"\"",
        "<urn:s> <urn:p> \"\"\"bad \\q\"\"\" .",
    ] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V12,
            iri("urn:scope"),
            limits(128, 0),
        );
        assert!(
            matches!(reader.next_item().await, Err(ReadError::Syntax(_))),
            "{text}"
        );
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn prefixed_names_unescape_punctuation_and_preserve_percent_escapes() {
    let text = br"PREFIX ex: <https://example.org/>
        ex:a\#b ex:p\;q ex:trailing\..
        ex:s ex:p ex:x%2fY, ex:other\,value, ex:\~initial .";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 1),
    );
    for (s, p, o) in [
        ("a#b", "p;q", "trailing."),
        ("s", "p", "x%2fY"),
        ("s", "p", "other,value"),
        ("s", "p", "~initial"),
    ] {
        let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
            panic!("expected quad");
        };
        assert_eq!(
            quad.triple().subject(),
            &rdf_structural_model::Subject::Iri(iri(&format!("https://example.org/{s}")))
        );
        assert_eq!(
            quad.triple().predicate(),
            &iri(&format!("https://example.org/{p}"))
        );
        assert_eq!(
            quad.triple().object(),
            &Term::Iri(iri(&format!("https://example.org/{o}")))
        );
    }
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn trig_uses_resolved_graph_and_datatype_names_with_escapes() {
    let text = br#"PREFIX ex: <urn:ex:> ex:g\/h { ex:s ex:p "x"^^ex:d\&t }"#;
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 1),
    );
    let graph = GraphName::Iri(iri("urn:ex:g/h"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected quad");
    };
    assert_eq!(quad.graph(), &graph);
    assert_eq!(
        quad.triple().object(),
        &Term::Literal(Literal::typed("x", iri("urn:ex:d&t")).unwrap())
    );
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn prefixed_escapes_keep_token_and_expansion_budgets_distinct() {
    let text = br"PREFIX : <urn:abc:> <urn:s> <urn:p> :a\..";
    for max in [9, 10] {
        let mut reader = TurtleReader::new(
            text.as_slice(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(max, 1),
        );
        if max == 9 {
            assert!(matches!(
                reader.next_item().await,
                Err(ReadError::TokenLimit { limit: 9 })
            ));
        } else {
            let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
                panic!("expected quad");
            };
            assert_eq!(quad.triple().object(), &Term::Iri(iri("urn:abc:a.")));
            assert_eq!(reader.next_item().await.unwrap(), None);
        }
    }
}

#[tokio::test]
async fn malformed_local_escapes_fail_closed() {
    for local in [r"x\q", r"x\u0041", "x%", "x%0z", "x%2", r"x\\", r"x\ "] {
        let text = format!("PREFIX ex: <urn:ex:> <urn:s> <urn:p> ex:{local} .");
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(128, 1),
        );
        assert!(
            matches!(reader.next_item().await, Err(ReadError::Syntax(_))),
            "{local}"
        );
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn anonymous_blank_nodes_are_fresh_and_keep_their_document_scope() {
    use rdf_structural_model::Subject;
    let text = b"[] <urn:p> [ \t\r\n ], [], _:anon0; <urn:q> _:anon0 .";
    let scope = iri("urn:scope");
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        scope.clone(),
        limits(64, 0),
    );
    let mut nodes = Vec::new();
    let mut subjects = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        let (Subject::BlankNode(subject), Term::BlankNode(object)) =
            (quad.triple().subject(), quad.triple().object())
        else {
            panic!("expected blank endpoints");
        };
        assert_eq!(subject.scope(), &scope);
        assert_eq!(object.scope(), &scope);
        subjects.push(subject.clone());
        nodes.push(object.clone());
    }
    assert_eq!(nodes.len(), 4);
    assert!(subjects.iter().all(|subject| subject == &subjects[0]));
    assert!(nodes.iter().all(|node| node != &subjects[0]));
    assert_ne!(nodes[0], nodes[1]);
    assert_ne!(nodes[0], nodes[2]);
    assert_ne!(nodes[1], nodes[2]);
    assert_eq!(nodes[2].label(), "anon0");
    assert_eq!(nodes[2], nodes[3]);
}

#[tokio::test]
async fn trig_anonymous_graphs_are_distinct_from_terms_and_other_graphs() {
    let source = b"GRAPH [] { [] <urn:p> [] } [\n] {}";
    let scope = iri("urn:scope");
    let mut reader = TurtleReader::new(
        source.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        scope.clone(),
        limits(64, 0),
    );
    let Some(DatasetItem::Graph(GraphName::BlankNode(graph))) = reader.next_item().await.unwrap()
    else {
        panic!("expected anonymous graph");
    };
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected quad in anonymous graph");
    };
    assert_eq!(quad.graph(), &GraphName::BlankNode(graph.clone()));
    let Term::BlankNode(object) = quad.triple().object() else {
        panic!("expected anonymous object");
    };
    assert_ne!(&graph, object);
    let Some(DatasetItem::Graph(GraphName::BlankNode(other))) = reader.next_item().await.unwrap()
    else {
        panic!("expected second anonymous graph");
    };
    assert_ne!(graph, other);
    assert_eq!(graph.scope(), &scope);
    assert_eq!(other.scope(), &scope);
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn refuses_truncated_brackets_and_anonymous_predicates() {
    for text in ["<urn:s> <urn:p> [ \r\n", "<urn:s> [] <urn:o> ."] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(64, 0),
        );
        assert!(
            matches!(reader.next_item().await, Err(ReadError::Syntax(_))),
            "{text}"
        );
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn connects_nested_property_lists_to_their_subject_and_object_positions() {
    let text =
        b"GRAPH <urn:g> { [ <urn:p> [ <urn:q> <urn:o>; ]; <urn:r> <urn:s> ] <urn:t> <urn:u> }";
    let scope = iri("urn:scope");
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        scope.clone(),
        limits(128, 0),
    );
    let graph = GraphName::Iri(iri("urn:g"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &graph);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 4);
    let Subject::BlankNode(outer) = quads[1].triple().subject() else {
        panic!("outer blank")
    };
    let Subject::BlankNode(inner) = quads[0].triple().subject() else {
        panic!("inner blank")
    };
    assert_ne!(outer, inner);
    assert_eq!(outer.scope(), &scope);
    assert_eq!(inner.scope(), &scope);
    assert_eq!(quads[0].triple().predicate(), &iri("urn:q"));
    assert_eq!(quads[1].triple().predicate(), &iri("urn:p"));
    assert_eq!(quads[1].triple().object(), &Term::BlankNode(inner.clone()));
    assert_eq!(
        quads[2].triple().subject(),
        &Subject::BlankNode(outer.clone())
    );
    assert_eq!(
        quads[3].triple().subject(),
        &Subject::BlankNode(outer.clone())
    );
}

#[tokio::test]
async fn streams_a_property_list_before_the_input_provides_its_closing_bracket() {
    let (mut input, source) = duplex(128);
    input
        .write_all(b"<urn:s> <urn:p> [ <urn:q> <urn:a>, ")
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    let first = {
        let mut read = std::pin::pin!(reader.next_item());
        std::future::poll_fn(|cx| {
            let Poll::Ready(result) = read.as_mut().poll(cx) else {
                panic!("the first inner item must not wait for the closing bracket");
            };
            Poll::Ready(result.unwrap())
        })
        .await
    };
    let Some(DatasetItem::Quad(first)) = first else {
        panic!("expected first inner triple");
    };
    assert_eq!(first.triple().predicate(), &iri("urn:q"));
    input.write_all(b"<urn:b> ], <urn:c> .").await.unwrap();
    input.shutdown().await.unwrap();
    let Some(DatasetItem::Quad(second)) = reader.next_item().await.unwrap() else {
        panic!("expected second inner triple")
    };
    assert_eq!(first.triple().subject(), second.triple().subject());
    let Some(DatasetItem::Quad(link)) = reader.next_item().await.unwrap() else {
        panic!("expected parent link")
    };
    let Subject::BlankNode(blank) = first.triple().subject() else {
        panic!("expected list blank")
    };
    assert_eq!(link.triple().object(), &Term::BlankNode(blank.clone()));
    let Some(DatasetItem::Quad(sibling)) = reader.next_item().await.unwrap() else {
        panic!("expected following object")
    };
    assert_eq!(sibling.triple().object(), &Term::Iri(iri("urn:c")));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn accepts_standalone_property_lists_and_rejects_invalid_closures() {
    let mut reader = TurtleReader::new(
        b"[ <urn:p> <urn:o> ] .".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Ok(Some(DatasetItem::Quad(_)))
    ));
    assert_eq!(reader.next_item().await.unwrap(), None);
    for input in [
        "[ <urn:p> <urn:o> .",
        "[ <urn:p> <urn:o> ]",
        "[ <urn:p> <urn:o>, ] .",
        "GRAPH [ <urn:p> <urn:o> ] {}",
    ] {
        let mut reader = TurtleReader::new(
            input.as_bytes(),
            Syntax::TriG,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(64, 0),
        );
        loop {
            match reader.next_item().await {
                Ok(Some(_)) => {}
                Err(ReadError::Syntax(_)) => break,
                result => panic!("{input}: {result:?}"),
            }
        }
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn refuses_excess_property_list_depth_before_reading_the_innermost_value() {
    let max = TurtleReader::<&[u8]>::MAX_NESTING_DEPTH;
    let input = format!("{}<urn:o>{} .", "[ <urn:p> ".repeat(max), "]".repeat(max));
    let mut reader = TurtleReader::new(
        input.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    for _ in 0..max {
        assert!(matches!(
            reader.next_item().await,
            Ok(Some(DatasetItem::Quad(_)))
        ));
    }
    assert_eq!(reader.next_item().await.unwrap(), None);

    let input = "[ <urn:p> ".repeat(max + 1);
    let mut reader = TurtleReader::new(
        input.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(64, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::NestingLimit { limit: 32 })
    ));
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
}

const FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
const NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";

#[tokio::test]
async fn empty_collections_use_nil_without_creating_list_cells() {
    let mut reader = TurtleReader::new(
        b"() <urn:p> () .".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected triple")
    };
    assert_eq!(quad.triple().subject(), &Subject::Iri(iri(NIL)));
    assert_eq!(quad.triple().object(), &Term::Iri(iri(NIL)));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn yields_list_members_before_the_next_member_or_closing_parenthesis_arrives() {
    let (mut input, source) = duplex(128);
    input.write_all(b"<urn:s> <urn:p> (<urn:a>").await.unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    let first = {
        let mut read = std::pin::pin!(reader.next_item());
        std::future::poll_fn(|cx| {
            let Poll::Ready(result) = read.as_mut().poll(cx) else {
                panic!("a complete member must be emitted before more input arrives");
            };
            Poll::Ready(result.unwrap())
        })
        .await
    };
    let Some(DatasetItem::Quad(first)) = first else {
        panic!("expected first edge")
    };
    assert_eq!(first.triple().predicate(), &iri(FIRST));
    assert_eq!(first.triple().object(), &Term::Iri(iri("urn:a")));
    let Subject::BlankNode(head) = first.triple().subject() else {
        panic!("expected list head")
    };
    input.write_all(b"<urn:b> ) .").await.unwrap();
    input.shutdown().await.unwrap();
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        quads.push(quad);
    }
    assert_eq!(quads.len(), 4);
    let Term::BlankNode(second) = quads[0].triple().object() else {
        panic!("expected second cell")
    };
    assert_ne!(head, second);
    assert_eq!(
        quads[0].triple().subject(),
        &Subject::BlankNode(head.clone())
    );
    assert_eq!(quads[0].triple().predicate(), &iri(REST));
    assert_eq!(
        quads[1].triple().subject(),
        &Subject::BlankNode(second.clone())
    );
    assert_eq!(quads[1].triple().predicate(), &iri(FIRST));
    assert_eq!(quads[1].triple().object(), &Term::Iri(iri("urn:b")));
    assert_eq!(
        quads[2].triple().subject(),
        &Subject::BlankNode(second.clone())
    );
    assert_eq!(quads[2].triple().predicate(), &iri(REST));
    assert_eq!(quads[2].triple().object(), &Term::Iri(iri(NIL)));
    assert_eq!(quads[3].triple().predicate(), &iri("urn:p"));
    assert_eq!(quads[3].triple().object(), &Term::BlankNode(head.clone()));
}

#[tokio::test]
async fn nests_collections_and_property_lists_in_the_same_named_graph() {
    let text = b"GRAPH <urn:g> { (<urn:a> [ <urn:p> (.5) ]) <urn:q> () }";
    let scope = iri("urn:scope");
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        scope.clone(),
        limits(128, 0),
    );
    let graph = GraphName::Iri(iri("urn:g"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &graph);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 8);
    let Subject::BlankNode(head) = quads[7].triple().subject() else {
        panic!("expected outer head")
    };
    let Term::BlankNode(second) = quads[1].triple().object() else {
        panic!("expected outer second cell")
    };
    let Subject::BlankNode(inner) = quads[2].triple().subject() else {
        panic!("expected inner head")
    };
    let Subject::BlankNode(property) = quads[4].triple().subject() else {
        panic!("expected property blank")
    };
    assert_eq!(head.scope(), &scope);
    assert_eq!(second.scope(), &scope);
    assert_eq!(inner.scope(), &scope);
    assert_eq!(property.scope(), &scope);
    assert_eq!(
        quads[0].triple().subject(),
        &Subject::BlankNode(head.clone())
    );
    assert_eq!(quads[4].triple().object(), &Term::BlankNode(inner.clone()));
    assert_eq!(
        quads[5].triple().subject(),
        &Subject::BlankNode(second.clone())
    );
    assert_eq!(
        quads[5].triple().object(),
        &Term::BlankNode(property.clone())
    );
    assert_eq!(quads[7].triple().object(), &Term::Iri(iri(NIL)));
    assert_eq!(
        quads[2].triple().object(),
        &Term::Literal(
            Literal::typed(".5", iri("http://www.w3.org/2001/XMLSchema#decimal")).unwrap()
        )
    );
}

#[tokio::test]
async fn refuses_truncated_collections_and_invalid_collection_positions() {
    for text in [
        "(<urn:a> .",
        "<urn:s> <urn:p> (<urn:a>",
        "() .",
        "GRAPH () {}",
    ] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::TriG,
            RdfVersion::V11,
            iri("urn:scope"),
            limits(128, 0),
        );
        loop {
            match reader.next_item().await {
                Ok(Some(_)) => {}
                Err(ReadError::Syntax(_)) => break,
                other => panic!("{text}: {other:?}"),
            }
        }
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn property_lists_and_collections_share_the_nesting_limit() {
    let text = format!("{}<urn:o>", "( [ <urn:p> ".repeat(17));
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    let error = reader.next_item().await.unwrap_err().to_string();
    assert_eq!(error, "nested RDF structures exceed 32 levels");
}

#[tokio::test]
async fn holds_nested_triple_terms_as_single_objects_without_asserting_them() {
    let text =
        b"GRAPH <urn:g> { _:same <urn:p> <<( _:same a <<( [] <urn:q> \"right\"@en--rtl )>> )>> }";
    let scope = iri("urn:scope");
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        scope.clone(),
        limits(128, 0),
    );
    let graph = GraphName::Iri(iri("urn:g"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected asserted triple")
    };
    assert_eq!(quad.graph(), &graph);
    assert_eq!(quad.triple().predicate(), &iri("urn:p"));
    let Term::Triple(outer) = quad.triple().object() else {
        panic!("expected nested term")
    };
    assert_eq!(outer.subject(), quad.triple().subject());
    assert_eq!(
        outer.predicate(),
        &iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type")
    );
    let Term::Triple(inner) = outer.object() else {
        panic!("expected inner term")
    };
    let Subject::BlankNode(anonymous) = inner.subject() else {
        panic!("expected anonymous subject")
    };
    assert_ne!(inner.subject(), outer.subject());
    assert_eq!(anonymous.scope(), &scope);
    assert_eq!(
        inner.object(),
        &Term::Literal(Literal::directional(
            "right",
            LanguageTag::try_new("en".into()).unwrap(),
            BaseDirection::Rtl
        ))
    );
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn waits_for_the_complete_triple_term_delimiter_across_reads() {
    let (mut input, source) = duplex(128);
    input
        .write_all(b"<urn:s> <urn:p> <<( <urn:a> <urn:b> 1 )>")
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    let mut event = std::pin::pin!(reader.next_item());
    std::future::poll_fn(|cx| {
        assert!(event.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    input.write_all(b"> .").await.unwrap();
    assert!(matches!(event.await.unwrap(), Some(DatasetItem::Quad(_))));
}

#[tokio::test]
async fn rejects_invalid_triple_term_positions_delimiters_and_versions() {
    let samples = [
        (
            RdfVersion::V11,
            "<urn:s> <urn:p> <<( <urn:a> <urn:b> <urn:o> )>> .",
        ),
        (
            RdfVersion::V12,
            "<<( <urn:a> <urn:b> <urn:c> )>> <urn:p> <urn:o> .",
        ),
        (
            RdfVersion::V12,
            "<urn:s> <urn:p> <<( <urn:a> <urn:b> <urn:o> ) > > .",
        ),
        (
            RdfVersion::V12,
            "<urn:s> <urn:p> <<( <urn:a> <urn:b> <urn:o> )>",
        ),
        (
            RdfVersion::V12,
            "<urn:s> <urn:p> <<( <urn:a> <urn:b> (<urn:o>) )>> .",
        ),
    ];
    for (version, text) in samples {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            version,
            iri("urn:scope"),
            limits(128, 0),
        );
        assert!(reader.next_item().await.is_err(), "{text}");
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
    let mut reader = TurtleReader::new(
        b"<urn:s> <urn:p> <<( <urn:a> <urn:b> <urn:o> )>> .".as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::Unsupported("triple term in RDF 1.1"))
    ));
}

#[tokio::test]
async fn collection_members_can_be_triple_terms_and_share_the_depth_bound() {
    let text = b"<urn:s> <urn:p> (<urn:a> <<( <urn:b> <urn:c> <urn:d> )>>) .";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        quads.push(quad);
    }
    assert_eq!(quads.len(), 5);
    assert_eq!(quads[2].triple().predicate(), &iri(FIRST));
    assert!(matches!(quads[2].triple().object(), Term::Triple(_)));

    let max = TurtleReader::<&[u8]>::MAX_NESTING_DEPTH;
    for (depth, accepts) in [(max - 1, true), (max, false)] {
        let document = format!(
            "<urn:s> <urn:p> ({}<urn:o>{}) .",
            "<<( <urn:x> <urn:y> ".repeat(depth),
            ")>>".repeat(depth)
        );
        let mut reader = TurtleReader::new(
            document.as_bytes(),
            Syntax::Turtle,
            RdfVersion::V12,
            iri("urn:scope"),
            limits(128, 0),
        );
        let result = reader.next_item().await;
        if accepts {
            assert!(matches!(result, Ok(Some(DatasetItem::Quad(_)))));
        } else {
            assert!(matches!(result, Err(ReadError::NestingLimit { limit: 32 })));
        }
    }
}

#[tokio::test]
async fn reified_subjects_and_objects_use_reifiers_without_asserting_quoted_triples() {
    let text = b"GRAPH <urn:g> { << <urn:s> <urn:p> <urn:o> ~ _:r >> <urn:q> << <urn:a> <urn:b> <urn:c>~>> }";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    let graph = GraphName::Iri(iri("urn:g"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &graph);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 3);
    let reifies = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies");
    for (quad, predicate) in [(&quads[0], "urn:p"), (&quads[1], "urn:b")] {
        assert_eq!(quad.triple().predicate(), &reifies);
        let Term::Triple(quoted) = quad.triple().object() else {
            panic!("quoted triple")
        };
        assert_eq!(quoted.predicate(), &iri(predicate));
    }
    let Subject::BlankNode(outer) = quads[0].triple().subject() else {
        panic!("reifier blank")
    };
    let Subject::BlankNode(inner) = quads[1].triple().subject() else {
        panic!("fresh reifier blank")
    };
    assert_ne!(outer, inner);
    assert_eq!(outer.label(), "r");
    assert_eq!(quads[2].triple().subject(), quads[0].triple().subject());
    assert_eq!(quads[2].triple().object(), &Term::BlankNode(inner.clone()));
}

#[tokio::test]
async fn reads_standalone_reification_and_refuses_it_in_rdf_11() {
    let text = b"<< <urn:s> <urn:p> <urn:o> ~ <urn:r> >> .";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected reification link")
    };
    assert_eq!(quad.triple().subject(), &Subject::Iri(iri("urn:r")));
    assert_eq!(reader.next_item().await.unwrap(), None);
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::Unsupported("reified triple in RDF 1.1"))
    ));
}

#[tokio::test]
async fn nested_reifiers_supply_the_subject_and_object_of_the_outer_quoted_term() {
    let input = b"<< << <urn:s> <urn:p> <urn:o> ~ <urn:left> >> <urn:q> << <urn:a> <urn:b> <urn:c> ~ <urn:right> >> ~ <urn:outer> >> .";
    let mut reader = TurtleReader::new(
        input.as_slice(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    for reifier in ["urn:left", "urn:right", "urn:outer"] {
        let Some(DatasetItem::Quad(link)) = reader.next_item().await.unwrap() else {
            panic!("reification link");
        };
        assert_eq!(link.triple().subject(), &Subject::Iri(iri(reifier)));
        let Term::Triple(quoted) = link.triple().object() else {
            panic!("triple term");
        };
        if reifier == "urn:outer" {
            assert_eq!(quoted.subject(), &Subject::Iri(iri("urn:left")));
            assert_eq!(quoted.object(), &Term::Iri(iri("urn:right")));
        }
    }
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn nested_reifiers_share_the_reader_depth_limit() {
    let text = "<< ".repeat(TurtleReader::<&[u8]>::MAX_NESTING_DEPTH + 1);
    let mut reader = TurtleReader::new(
        text.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::NestingLimit { limit: 32 })
    ));
}

#[tokio::test]
async fn emits_the_base_triple_and_routes_annotations_to_named_and_fresh_reifiers() {
    let text = b"GRAPH <urn:g> { <urn:s> <urn:p> <urn:o> ~ <urn:r> {| <urn:a> <urn:x> |} {| <urn:b> <urn:y> |}, <urn:other> }";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    let graph = GraphName::Iri(iri("urn:g"));
    assert_eq!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Graph(graph.clone()))
    );
    let mut quads = Vec::new();
    while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
        assert_eq!(quad.graph(), &graph);
        quads.push(quad);
    }
    assert_eq!(quads.len(), 6);
    let base = quads[0].triple();
    let reifies = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies");
    for i in [1, 3] {
        assert_eq!(quads[i].triple().predicate(), &reifies);
        assert_eq!(quads[i].triple().object(), &Term::triple(base.clone()));
        assert_eq!(quads[i + 1].triple().subject(), quads[i].triple().subject());
    }
    assert_eq!(quads[1].triple().subject(), &Subject::Iri(iri("urn:r")));
    assert!(matches!(quads[3].triple().subject(), Subject::BlankNode(_)));
    assert_eq!(quads[5].triple().object(), &Term::Iri(iri("urn:other")));
}

#[tokio::test]
async fn annotation_reifiers_can_repeat_and_require_rdf_12() {
    let text = b"<urn:s> <urn:p> <urn:o> ~ <urn:r> ~ .";
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    for _ in 0..3 {
        assert!(matches!(
            reader.next_item().await,
            Ok(Some(DatasetItem::Quad(_)))
        ));
    }
    assert_eq!(reader.next_item().await.unwrap(), None);
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V11,
        iri("urn:scope"),
        limits(128, 0),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::Unsupported("annotation in RDF 1.1"))
    ));
}

#[tokio::test]
async fn version_announcements_are_hints_in_rdf_12_mode() {
    let text = br#"@version '1.2'.
        VERSION "1.2-basic"
        <urn:s> <urn:p> <<( <urn:a> <urn:b> <urn:o> )>> .
        @version "1.2-basic"."#;
    let mut reader = TurtleReader::new(
        text.as_slice(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(128, 0),
    );
    assert!(matches!(
        reader.next_item().await.unwrap(),
        Some(DatasetItem::Quad(_))
    ));
    assert_eq!(reader.next_item().await.unwrap(), None);
}

#[tokio::test]
async fn refuses_unknown_version_labels_and_announcements_in_rdf_11_mode() {
    for (version, text) in [
        (RdfVersion::V12, "VERSION '9.9'"),
        (RdfVersion::V11, "@version '1.2-basic'."),
    ] {
        let mut reader = TurtleReader::new(
            text.as_bytes(),
            Syntax::Turtle,
            version,
            iri("urn:scope"),
            limits(128, 0),
        );
        assert!(matches!(
            reader.next_item().await,
            Err(ReadError::Unsupported("version directive or value"))
        ));
        assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn separates_prefix_directive_from_adjacent_empty_prefix_name() {
    for (syntax, version) in [
        (Syntax::Turtle, RdfVersion::V11),
        (Syntax::Turtle, RdfVersion::V12),
        (Syntax::TriG, RdfVersion::V11),
        (Syntax::TriG, RdfVersion::V12),
    ] {
        let input = b"@prefix:<urn:test:>.:s :p :o.";
        let mut reader = TurtleReader::new(
            input.as_slice(),
            syntax,
            version,
            iri("urn:scope"),
            limits(64, 1),
        );
        let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
            panic!("expected asserted triple");
        };
        assert_eq!(quad.triple().subject(), &Subject::Iri(iri("urn:test:s")));
        assert_eq!(quad.triple().predicate(), &iri("urn:test:p"));
        assert_eq!(quad.triple().object(), &Term::Iri(iri("urn:test:o")));
        assert!(reader.next_item().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn separates_language_suffix_from_adjacent_collection_members() {
    for (version, input, expected) in [
        (
            RdfVersion::V11,
            b"@prefix : <urn:test:>. :s :p (\"hi\"@en:o \"x\"@en+1 \"y\"@en24).".as_slice(),
            Literal::language_tagged("hi", LanguageTag::try_new("en".to_owned()).unwrap()),
        ),
        (
            RdfVersion::V12,
            b"@prefix : <urn:test:>. :s :p (\"hi\"@en--rtl:o \"x\"@en+1 \"y\"@en--ltr24)."
                .as_slice(),
            Literal::directional(
                "hi",
                LanguageTag::try_new("en".to_owned()).unwrap(),
                BaseDirection::Rtl,
            ),
        ),
    ] {
        let mut reader = TurtleReader::new(
            input,
            Syntax::Turtle,
            version,
            iri("urn:scope"),
            limits(64, 1),
        );
        let mut members = Vec::new();
        while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
            if quad.triple().predicate().as_str()
                == "http://www.w3.org/1999/02/22-rdf-syntax-ns#first"
            {
                members.push(quad.triple().object().clone());
            }
        }
        let last_string = if version == RdfVersion::V12 {
            Literal::directional(
                "y",
                LanguageTag::try_new("en".to_owned()).unwrap(),
                BaseDirection::Ltr,
            )
        } else {
            Literal::language_tagged("y", LanguageTag::try_new("en".to_owned()).unwrap())
        };
        assert_eq!(
            members,
            vec![
                Term::Literal(expected),
                Term::Iri(iri("urn:test:o")),
                Term::Literal(Literal::language_tagged(
                    "x",
                    LanguageTag::try_new("en".to_owned()).unwrap()
                )),
                Term::Literal(
                    Literal::typed("+1", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap()
                ),
                Term::Literal(last_string),
                Term::Literal(
                    Literal::typed("24", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap()
                ),
            ]
        );
    }
}

#[tokio::test]
async fn separates_numeric_shorthand_from_adjacent_rdf_tokens() {
    let text = b"@prefix : <urn:ex:>. @prefix e-foo: <urn:exp:>. @prefix e: <urn:e:>.
        :s :p 1.:next :p 2.e-foo:s :p 1.e2.:s :list (1-2.5+3E-4 .4.5 0e:member).";
    for (syntax, version) in [
        (Syntax::Turtle, RdfVersion::V11),
        (Syntax::Turtle, RdfVersion::V12),
        (Syntax::TriG, RdfVersion::V11),
        (Syntax::TriG, RdfVersion::V12),
    ] {
        let mut reader = TurtleReader::new(
            text.as_slice(),
            syntax,
            version,
            iri("urn:scope"),
            limits(64, 3),
        );
        let numeric = |lexical, datatype| {
            Term::Literal(
                Literal::typed(
                    lexical,
                    iri(&format!("http://www.w3.org/2001/XMLSchema#{datatype}")),
                )
                .unwrap(),
            )
        };
        for (subject, lexical, datatype) in [
            ("urn:ex:s", "1", "integer"),
            ("urn:ex:next", "2", "integer"),
            ("urn:exp:s", "1.e2", "double"),
        ] {
            let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
                panic!("expected asserted triple");
            };
            assert_eq!(quad.triple().subject(), &Subject::Iri(iri(subject)));
            assert_eq!(quad.triple().object(), &numeric(lexical, datatype));
        }

        let mut members = Vec::new();
        while let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() {
            if quad.triple().predicate().as_str()
                == "http://www.w3.org/1999/02/22-rdf-syntax-ns#first"
            {
                members.push(quad.triple().object().clone());
            }
        }
        assert_eq!(
            members,
            [
                numeric("1", "integer"),
                numeric("-2.5", "decimal"),
                numeric("+3E-4", "double"),
                numeric(".4", "decimal"),
                numeric(".5", "decimal"),
                numeric("0", "integer"),
                Term::Iri(iri("urn:e:member")),
            ]
        );
    }
}

#[tokio::test]
async fn delivers_numeric_statement_without_waiting_for_the_next_name() {
    let (mut input, source) = duplex(128);
    input
        .write_all(b"@prefix : <urn:ex:>. :s :p 1.")
        .await
        .unwrap();
    let mut reader = TurtleReader::new(
        source,
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(64, 1),
    );
    let mut item = std::pin::pin!(reader.next_item());
    std::future::poll_fn(|cx| {
        assert!(
            item.as_mut().poll(cx).is_pending(),
            "1. could still become a decimal"
        );
        Poll::Ready(())
    })
    .await;
    input.write_all(b":").await.unwrap();
    std::future::poll_fn(|cx| {
        assert!(matches!(
            item.as_mut().poll(cx),
            Poll::Ready(Ok(Some(DatasetItem::Quad(_))))
        ));
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn numeric_lookahead_charges_only_bytes_in_the_committed_token() {
    let digits = "1".repeat(64);
    let prefix = "@prefix : <urn:ex:>. :s :p";
    let compact = format!("{prefix} {digits}.:s :p <urn:o>.");
    let mut reader = TurtleReader::new(
        compact.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(64, 1),
    );
    let Some(DatasetItem::Quad(quad)) = reader.next_item().await.unwrap() else {
        panic!("expected exact-limit numeric token");
    };
    assert_eq!(
        quad.triple().object(),
        &Term::Literal(
            Literal::typed(
                digits.clone(),
                iri("http://www.w3.org/2001/XMLSchema#integer")
            )
            .unwrap()
        )
    );
    assert!(reader.next_item().await.unwrap().is_some());
    assert!(reader.next_item().await.unwrap().is_none());

    let oversized = format!("{prefix} {digits}.e2.");
    let mut reader = TurtleReader::new(
        oversized.as_bytes(),
        Syntax::Turtle,
        RdfVersion::V12,
        iri("urn:scope"),
        limits(64, 1),
    );
    assert!(matches!(
        reader.next_item().await,
        Err(ReadError::TokenLimit { limit: 64 })
    ));
    assert!(matches!(reader.next_item().await, Err(ReadError::Stopped)));
}
