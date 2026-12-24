//! Anonymous nodes written as `[ … ]`, and RDF 1.2 without its announcement.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, GraphName, Subject, Term};
use rdf_turtle_codec::{
    BlankNodeView, GraphView, IriView, LanguageView, LiteralView, ObjectView, RdfVersion,
    ReadLimits, SubjectView, Syntax, TripleView, TurtleReader, TurtleWriter, WriteError,
};

fn limit(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:scope".into()).unwrap()
}

fn iri(text: &str) -> IriView<'_> {
    IriView::parse(text).unwrap()
}

fn text(value: &str) -> ObjectView<'_> {
    ObjectView::Literal(LiteralView::string(value))
}

fn writer() -> TurtleWriter<Vec<u8>> {
    TurtleWriter::new(Vec::new(), scope(), RdfVersion::V12, limit(256))
        .without_version_announcement()
}

async fn written(writer: TurtleWriter<Vec<u8>>) -> String {
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

async fn quads(document: &str) -> Vec<(GraphName, Subject, String, Term)> {
    let limits = ReadLimits {
        token_bytes: limit(256),
        prefixes: 0,
    };
    let mut reader = TurtleReader::new(
        document.as_bytes(),
        Syntax::TriG,
        RdfVersion::V12,
        scope(),
        limits,
    );
    let mut quads = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if let DatasetItem::Quad(quad) = item {
            let triple = quad.triple();
            quads.push((
                quad.graph().clone(),
                triple.subject().clone(),
                triple.predicate().as_str().to_owned(),
                triple.object().clone(),
            ));
        }
    }
    quads
}

#[tokio::test]
async fn statements_continue_around_nested_nodes() {
    let mut writer = writer();
    let (subject, p, q) = (SubjectView::Iri(iri("urn:s")), iri("urn:p"), iri("urn:q"));
    writer
        .write_triple(TripleView::new(subject, p, text("before")))
        .await
        .unwrap();
    writer
        .begin_anonymous(GraphView::Default, subject, p)
        .await
        .unwrap();
    writer.write_property(p, text("1")).await.unwrap();
    writer.write_property(p, text("2")).await.unwrap();
    writer.begin_nested_anonymous(q).await.unwrap();
    writer.end_anonymous().await.unwrap();
    writer.begin_nested_anonymous(q).await.unwrap();
    writer.write_property(q, text("3")).await.unwrap();
    writer.end_anonymous().await.unwrap();
    writer.write_property(p, text("4")).await.unwrap();
    writer.end_anonymous().await.unwrap();
    writer
        .write_triple(TripleView::new(subject, p, text("after")))
        .await
        .unwrap();
    writer
        .write_triple(TripleView::new(subject, q, text("last")))
        .await
        .unwrap();
    let document = written(writer).await;
    assert_eq!(
        document,
        concat!(
            "<urn:s> <urn:p> \"before\" , [ <urn:p> \"1\" , \"2\" ; ",
            "<urn:q> [ ] , [ <urn:q> \"3\" ] ; <urn:p> \"4\" ] , \"after\" ;\n",
            "    <urn:q> \"last\" .\n",
        )
    );
    let quads = quads(&document).await;
    assert_eq!(quads.len(), 10);
    let named = Subject::Iri(Iri::parse_owned("urn:s".into()).unwrap());
    let outer = quads.iter().find_map(|quad| match &quad.3 {
        Term::BlankNode(node) if quad.1 == named => Some(node),
        _ => None,
    });
    let outer = outer.unwrap();
    let inside = quads
        .iter()
        .filter(|quad| quad.1 == Subject::BlankNode(outer.clone()));
    assert_eq!(inside.count(), 5);
}

#[tokio::test]
async fn a_named_graph_stays_open_around_an_anonymous_node() {
    let mut writer = writer();
    let graph = GraphView::Iri(iri("urn:g"));
    let blank = BlankNodeView::try_new(iri("urn:scope"), "x").unwrap();
    for _ in 0..2 {
        writer
            .begin_anonymous(graph, SubjectView::BlankNode(blank), iri("urn:p"))
            .await
            .unwrap();
        let object = ObjectView::BlankNode(blank);
        writer.write_property(iri("urn:q"), object).await.unwrap();
        writer.end_anonymous().await.unwrap();
    }
    let document = written(writer).await;
    assert_eq!(
        document,
        "GRAPH <urn:g> { _:b78 <urn:p> [ <urn:q> _:b78 ] , [ <urn:q> _:b78 ] . }\n"
    );
    assert_eq!(quads(&document).await.len(), 4);
}

#[tokio::test]
async fn calls_out_of_order_are_refused_and_write_nothing() {
    let mut writer = writer();
    let (subject, p) = (SubjectView::Iri(iri("urn:s")), iri("urn:p"));
    let closed = [
        writer.write_property(p, text("x")).await,
        writer.begin_nested_anonymous(p).await,
        writer.end_anonymous().await,
    ];
    for result in closed {
        assert!(matches!(result, Err(WriteError::NoAnonymousNode)));
    }
    writer
        .begin_anonymous(GraphView::Default, subject, p)
        .await
        .unwrap();
    let open = [
        writer
            .write_triple(TripleView::new(subject, p, text("x")))
            .await,
        writer.begin_anonymous(GraphView::Default, subject, p).await,
    ];
    for result in open {
        assert!(matches!(result, Err(WriteError::OpenAnonymousNode)));
    }
    let long = "x".repeat(300);
    assert!(matches!(
        writer.write_property(p, text(&long)).await,
        Err(WriteError::Limit { .. })
    ));
    writer.write_property(p, text("y")).await.unwrap();
    writer.end_anonymous().await.unwrap();
    assert_eq!(
        written(writer).await,
        "<urn:s> <urn:p> [ <urn:p> \"y\" ] .\n"
    );
}

#[tokio::test]
async fn a_document_with_an_open_node_does_not_finish() {
    let mut writer = writer();
    writer
        .begin_anonymous(
            GraphView::Default,
            SubjectView::Iri(iri("urn:s")),
            iri("urn:p"),
        )
        .await
        .unwrap();
    assert!(matches!(
        writer.finish().await,
        Err(WriteError::OpenAnonymousNode)
    ));
}

#[tokio::test]
async fn nesting_ends_at_its_limit() {
    let mut writer = writer();
    writer
        .begin_anonymous(
            GraphView::Default,
            SubjectView::Iri(iri("urn:s")),
            iri("urn:p"),
        )
        .await
        .unwrap();
    let limit = TurtleWriter::<Vec<u8>>::DEFAULT_NESTING_LIMIT;
    for _ in 1..limit {
        writer.begin_nested_anonymous(iri("urn:p")).await.unwrap();
    }
    assert!(matches!(
        writer.begin_nested_anonymous(iri("urn:p")).await,
        Err(WriteError::NestingLimit)
    ));
    for _ in 0..limit {
        writer.end_anonymous().await.unwrap();
    }
    assert_eq!(quads(&written(writer).await).await.len(), limit);
}

/// A node takes any number of properties, each within the item limit.
#[tokio::test]
async fn the_item_limit_does_not_bound_a_node() {
    let mut writer = writer();
    writer
        .begin_anonymous(
            GraphView::Default,
            SubjectView::Iri(iri("urn:s")),
            iri("urn:p"),
        )
        .await
        .unwrap();
    for index in 0..1_000 {
        let value = index.to_string();
        writer
            .write_property(iri("urn:q"), text(&value))
            .await
            .unwrap();
    }
    writer.end_anonymous().await.unwrap();
    assert_eq!(quads(&written(writer).await).await.len(), 1_001);
}

#[tokio::test]
async fn rdf_1_2_terms_are_written_without_the_announcement() {
    let mut writer = writer();
    let greeting = LiteralView::directional(
        "shalom",
        LanguageView::new_unchecked("he"),
        rdf_structural_model::BaseDirection::Rtl,
    );
    writer
        .write_triple(TripleView::new(
            SubjectView::Iri(iri("urn:s")),
            iri("urn:p"),
            ObjectView::Literal(greeting),
        ))
        .await
        .unwrap();
    assert_eq!(
        written(writer).await,
        "<urn:s> <urn:p> \"shalom\"@he--rtl .\n"
    );
}

/// `<<( <urn:s> <urn:p> object )>>`, `depth` times around a literal.
fn with_nested(depth: usize, object: ObjectView<'_>, use_it: &mut dyn FnMut(ObjectView<'_>)) {
    if depth == 0 {
        return use_it(object);
    }
    let triple = TripleView::new(SubjectView::Iri(iri("urn:s")), iri("urn:p"), object);
    with_nested(depth - 1, ObjectView::Triple((&triple).into()), use_it);
}

#[test]
fn the_triple_nesting_limit_is_the_callers_up_to_the_maximum() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (limit, depth, fits) in [
        (32, 32, true),
        (32, 33, false),
        (128, 128, true),
        (2, 3, false),
        (usize::MAX, 128, true),
        (usize::MAX, 129, false),
    ] {
        with_nested(depth, text("x"), &mut |object| {
            let mut writer = TurtleWriter::new(
                Vec::new(),
                scope(),
                RdfVersion::V12,
                NonZeroUsize::new(16 * 1024).unwrap(),
            )
            .with_triple_nesting_limit(limit);
            let triple = TripleView::new(SubjectView::Iri(iri("urn:s")), iri("urn:p"), object);
            let result = runtime.block_on(writer.write_triple(triple));
            match result {
                Ok(()) => assert!(fits, "{limit} {depth}"),
                Err(WriteError::NestingLimit) => assert!(!fits, "{limit} {depth}"),
                Err(other) => panic!("{other}"),
            }
        });
    }
}

#[tokio::test]
async fn a_writer_without_nesting_refuses_an_anonymous_node() {
    let mut writer = writer().with_nesting_limit(0);
    let begun = writer
        .begin_anonymous(
            GraphView::Default,
            SubjectView::Iri(iri("urn:s")),
            iri("urn:p"),
        )
        .await;
    assert!(matches!(begun, Err(WriteError::NestingLimit)));
    assert_eq!(written(writer).await, "");
}
