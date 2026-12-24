//! Whether a document wrote a literal's datatype, read and written back.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{
    DatatypeOrigin, GraphView, IriView, LiteralView, ObjectView, QuadView, RdfVersion, ReadLimits,
    SubjectView, Syntax, TripleView, TurtleReader, TurtleWriter,
};

const WRITTEN: Option<DatatypeOrigin> = Some(DatatypeOrigin::Written);
const IMPLIED: Option<DatatypeOrigin> = Some(DatatypeOrigin::Implied);
const HEAD: &str = "PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>\n";
const LIMIT: NonZeroUsize = NonZeroUsize::new(4096).unwrap();

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn reader(text: &str) -> TurtleReader<&[u8]> {
    let limits = ReadLimits {
        token_bytes: LIMIT,
        prefixes: 4,
    };
    TurtleReader::new(
        text.as_bytes(),
        Syntax::TriG,
        RdfVersion::V12,
        iri("urn:scope"),
        limits,
    )
}

/// The answers for each item, which both pulls must agree on.
async fn origins(body: &str) -> Vec<Option<DatatypeOrigin>> {
    let text = format!("{HEAD}{body}");
    let mut lending = reader(&text);
    let mut lent = Vec::new();
    while let Some(item) = lending.lend_item().await.unwrap() {
        lent.push(item.datatype_origin());
    }
    assert_eq!(lending.datatype_origin(), None);
    let mut owning = reader(&text);
    let mut owned = Vec::new();
    while owning.next_item().await.unwrap().is_some() {
        owned.push(owning.datatype_origin());
    }
    assert_eq!(lent, owned, "{body}");
    lent
}

#[tokio::test]
async fn each_object_has_its_own_answer() {
    let body = r#"<urn:s> <urn:p> "a", "a"^^xsd:string, "a"@en, "a"@en--ltr, 1, true,
        "1"^^xsd:integer, "a"^^<urn:d>, <urn:o>, _:b, [], '''a'''^^xsd:string ."#;
    assert_eq!(
        origins(body).await,
        [
            IMPLIED, WRITTEN, IMPLIED, IMPLIED, IMPLIED, IMPLIED, WRITTEN, WRITTEN, None, None,
            None, WRITTEN
        ]
    );
    assert_eq!(origins("<urn:g> { }").await, [None]);
}

#[tokio::test]
async fn nested_statements_have_their_own_answers() {
    // The cells of a list: first, rest, first, rest, and the statement.
    let list = origins(r#"<urn:s> <urn:p> ( "a" "a"^^xsd:string ) ."#).await;
    assert_eq!(list.iter().filter(|origin| **origin == IMPLIED).count(), 1);
    assert_eq!(list.iter().filter(|origin| **origin == WRITTEN).count(), 1);
    assert_eq!(list.iter().filter(|origin| origin.is_none()).count(), 3);
    for (object, origin) in [
        (r#""a""#, IMPLIED),
        (r#""a"^^xsd:string"#, WRITTEN),
        ("<urn:o>", None),
    ] {
        let term =
            format!("<urn:s> <urn:p> <<( <urn:a> <urn:b> <<( <urn:c> <urn:d> {object} )>> )>> .");
        assert_eq!(origins(&term).await, [origin]);
        // What the reifier reifies, and the statement about the reifier.
        let reified = format!(r#"<< <urn:s> <urn:p> {object} >> <urn:q> "b" ."#);
        assert_eq!(origins(&reified).await, [origin, IMPLIED]);
        // The statement, what its reifier reifies, and the annotation.
        let annotated = format!(r#"<urn:s> <urn:p> {object} {{| <urn:q> "b"^^xsd:string |}} ."#);
        assert_eq!(origins(&annotated).await, [origin, origin, WRITTEN]);
    }
}

#[tokio::test]
async fn a_failed_pull_has_no_answer() {
    let mut reader = reader(r#"<urn:s> <urn:p> "a" , ; "#);
    assert!(reader.next_item().await.unwrap().is_some());
    assert_eq!(reader.datatype_origin(), IMPLIED);
    assert!(reader.next_item().await.is_err());
    assert_eq!(reader.datatype_origin(), None);
}

/// Read `text` and write each statement with the answer the reader gave.
async fn copy(text: &str) -> String {
    let mut reader = reader(text);
    let mut writer = TurtleWriter::new(Vec::new(), iri("urn:scope"), RdfVersion::V12, LIMIT)
        .without_version_announcement();
    while let Some(lent) = reader.lend_item().await.unwrap() {
        let origin = lent.datatype_origin();
        let DatasetItem::Quad(quad) = lent.item() else {
            continue;
        };
        let quad = QuadView::from(&quad).with_datatype_origin(origin);
        writer.write_dataset_item(quad).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_copy_keeps_what_was_written() {
    const STRING: &str = "<http://www.w3.org/2001/XMLSchema#string>";
    let text = format!(
        "<urn:s> <urn:p> \"a\", \"a\"^^{STRING}, \"a\"@en, 1, \
         <<( <urn:a> <urn:b> <<( <urn:c> <urn:d> \"x\"^^{STRING} )>> )>>, \
         <<( <urn:a> <urn:b> <<( <urn:c> <urn:d> \"x\" )>> )>> ."
    );
    let copied = copy(&text).await;
    assert_eq!(copied.matches(STRING).count(), 2, "{copied}");
    assert_eq!(copy(&copied).await, copied);
    assert_eq!(origins(&copied).await, origins(&text).await);
}

#[tokio::test]
async fn the_datatype_is_written_only_on_request() {
    let string = "http://www.w3.org/2001/XMLSchema#string";
    let view = |text| IriView::parse(text).unwrap();
    let typed = LiteralView::typed("a", view(string)).unwrap();
    let object = ObjectView::Literal(typed);
    let triple = TripleView::new(SubjectView::Iri(view("urn:s")), view("urn:p"), object);
    let mut writer = TurtleWriter::new(Vec::new(), iri("urn:scope"), RdfVersion::V11, LIMIT);
    writer.write_triple(triple).await.unwrap();
    writer
        .write_triple(triple.with_datatype_origin(DatatypeOrigin::Written))
        .await
        .unwrap();
    writer
        .write_triple(triple.with_datatype_origin(DatatypeOrigin::Implied))
        .await
        .unwrap();
    writer
        .begin_anonymous(
            GraphView::Default,
            SubjectView::Iri(view("urn:s")),
            view("urn:q"),
        )
        .await
        .unwrap();
    writer
        .write_property(view("urn:p"), object.with_datatype_origin(WRITTEN))
        .await
        .unwrap();
    writer.write_property(view("urn:p"), object).await.unwrap();
    writer.end_anonymous().await.unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(text.matches(string).count(), 2, "{text}");
    assert_eq!(text.matches("\"a\"").count(), 5, "{text}");
}
