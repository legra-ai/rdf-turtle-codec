//! Borrowed statements are written as their owned counterparts are, and
//! writing an item never flushes the sink.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_structural_model::{BaseDirection, ModelError, RDF_DIR_LANG_STRING, RDF_LANG_STRING};
use rdf_turtle_codec::{
    BlankNodeView, DatasetItemView, GraphView, IriView, LanguageView, LiteralView, ObjectView,
    QuadView, RdfVersion, ReadLimits, SubjectView, Syntax, TripleView, TurtleReader, TurtleWriter,
};
use tokio::io::{AsyncWrite, BufWriter};

const DOCUMENT: &str = concat!(
    "VERSION \"1.2\"\n",
    "GRAPH <urn:empty> { }\n",
    "<urn:s> <urn:p> 1 , \"chat\"@fr-CA , \"chat\"@he--rtl .\n",
    "GRAPH _:b67 { _:b73 <urn:p> <<( <urn:a> a <<( <urn:a> <urn:b> \"c\\n\" )>> )>> . }\n",
);

fn limit() -> NonZeroUsize {
    NonZeroUsize::new(256).unwrap()
}

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:scope".into()).unwrap()
}

fn iri(text: &str) -> IriView<'_> {
    IriView::parse(text).unwrap()
}

fn writer<W: AsyncWrite + Unpin>(sink: W) -> TurtleWriter<W> {
    TurtleWriter::new(sink, scope(), RdfVersion::V12, limit())
}

fn reader(text: &str) -> TurtleReader<&[u8]> {
    let limits = ReadLimits {
        token_bytes: limit(),
        prefixes: 0,
    };
    TurtleReader::new(
        text.as_bytes(),
        Syntax::TriG,
        RdfVersion::V12,
        scope(),
        limits,
    )
}

#[tokio::test]
async fn views_write_the_callers_own_text() {
    let mut writer = writer(Vec::new());
    let empty = GraphView::Iri(iri("urn:empty"));
    writer
        .write_dataset_item(DatasetItemView::Graph(empty))
        .await
        .unwrap();
    let integer = iri("http://www.w3.org/2001/XMLSchema#integer");
    for literal in [
        LiteralView::typed("1", integer).unwrap(),
        LiteralView::language_tagged("chat", LanguageView::parse("fr-CA").unwrap()),
        LiteralView::directional(
            "chat",
            LanguageView::parse("he").unwrap(),
            BaseDirection::Rtl,
        ),
    ] {
        let subject = SubjectView::Iri(iri("urn:s"));
        let triple = TripleView::new(subject, iri("urn:p"), ObjectView::Literal(literal));
        writer.write_triple(triple).await.unwrap();
    }
    // Our reader gives a source label `g` back as the node's label.
    let blank = |label| BlankNodeView::try_new(iri("urn:scope"), label).unwrap();
    let subject = SubjectView::Iri(iri("urn:a"));
    let literal = ObjectView::Literal(LiteralView::string("c\n"));
    let innermost = TripleView::new(subject, iri("urn:b"), literal);
    let rdf_type = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type");
    let inner = TripleView::new(subject, rdf_type, ObjectView::Triple((&innermost).into()));
    let triple = TripleView::new(
        SubjectView::BlankNode(blank("s")),
        iri("urn:p"),
        ObjectView::Triple((&inner).into()),
    );
    let quad = QuadView::new(triple, GraphView::BlankNode(blank("g")));
    writer.write_dataset_item(quad).await.unwrap();
    let output = writer.finish().await.unwrap();
    assert_eq!(String::from_utf8(output).unwrap(), DOCUMENT);
}

#[tokio::test]
async fn lent_items_are_written_as_owned_ones_are() {
    let (mut lent, mut owned) = (writer(Vec::new()), writer(Vec::new()));
    let mut source = reader(DOCUMENT);
    while let Some(item) = source.lend_item().await.unwrap() {
        lent.write_dataset_item(&item.item()).await.unwrap();
    }
    let mut source = reader(DOCUMENT);
    while let Some(item) = source.next_item().await.unwrap() {
        owned.write_dataset_item(&item).await.unwrap();
    }
    let lent = lent.finish().await.unwrap();
    assert!(!lent.is_empty());
    assert_eq!(lent, owned.finish().await.unwrap());
}

#[test]
fn views_do_not_lose_validation() {
    assert!(IriView::parse("http://example.org/a b").is_err());
    assert!(LanguageView::parse("not a tag").is_err());
    assert_eq!(
        BlankNodeView::try_new(iri("urn:scope"), ""),
        Err(ModelError::EmptyBlankNode)
    );
    for datatype in [RDF_LANG_STRING, RDF_DIR_LANG_STRING] {
        assert_eq!(
            LiteralView::typed("x", iri(datatype)),
            Err(ModelError::InconsistentLiteralFacets)
        );
    }
}

#[tokio::test]
async fn written_items_stay_in_a_buffered_sink_until_the_flush() {
    let mut output = Vec::new();
    let mut buffered = BufWriter::new(&mut output);
    let mut writer = writer(&mut buffered);
    let triple = TripleView::new(
        SubjectView::Iri(iri("urn:s")),
        iri("urn:p"),
        ObjectView::Iri(iri("urn:o")),
    );
    writer.write_triple(triple).await.unwrap();
    drop(writer);
    let open = b"VERSION \"1.2\"\n<urn:s> <urn:p> <urn:o>";
    assert_eq!(buffered.buffer(), open);
    assert!(buffered.get_ref().is_empty());

    let mut writer = self::writer(&mut buffered);
    writer.flush().await.unwrap();
    drop(writer);
    assert!(buffered.buffer().is_empty());
    assert_eq!(output, open);
}
