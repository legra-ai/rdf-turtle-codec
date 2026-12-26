//! A body that is encoded first, and the header that goes in front of it.

use std::collections::BTreeSet;

use iri_namespace::PrefixMap;
use rdf_structural_model::{BaseDirection, DatasetItem};
use rdf_turtle_codec::{
    DatasetItemView, GraphView, IriView, LanguageView, LiteralView, NestedView, ObjectView,
    QuadView, RdfVersion, ReadLimits, SubjectView, Syntax, TripleView, TurtleEncoder, TurtleHeader,
    TurtleReader, TurtleWriter, WriteError, WriterLimits,
};

use super::{LIMITS, Random, iri, known, label, triple};

/// The prefixes of an encoder, and how many it may have.
fn configured(random: &mut Random, version: RdfVersion) -> impl Fn() -> TurtleEncoder + use<> {
    let prefixes = [2, 8][random.below(2)];
    let (at_start, uses_known, generated) =
        (random.below(3) == 0, random.below(3) > 0, random.below(4));
    let quiet = random.below(3) == 0;
    move || {
        let limits = WriterLimits { prefixes, ..LIMITS };
        let mut encoder = TurtleEncoder::new(iri("urn:scope"), version, limits);
        if at_start {
            let mut start = PrefixMap::default();
            start.declare(label("start"), iri("urn:e:a/")).unwrap();
            encoder = encoder.with_prefixes(&start);
        }
        if uses_known {
            encoder = encoder.with_known_prefixes(&known());
        }
        if generated > 0 {
            encoder = encoder.with_generated_prefixes(generated);
        }
        if quiet {
            encoder = encoder.without_version_announcement();
        }
        encoder
    }
}

fn document(header: &TurtleHeader, body: &[u8]) -> Vec<u8> {
    let mut text = Vec::new();
    header.encode(&mut text);
    text.extend_from_slice(body);
    text
}

/// The statements in their order, and the names of the graphs. Reading fails
/// if the document uses a prefix that it does not declare.
async fn content(document: &[u8], syntax: Syntax) -> (Vec<DatasetItem>, BTreeSet<String>) {
    let limits = ReadLimits {
        token_bytes: LIMITS.item_bytes,
        prefixes: 100,
    };
    let mut reader = TurtleReader::new(document, syntax, RdfVersion::V12, iri("urn:read"), limits);
    let (mut statements, mut graphs) = (Vec::new(), BTreeSet::new());
    loop {
        match reader.next_item().await {
            Ok(Some(DatasetItem::Graph(graph))) => {
                graphs.insert(format!("{graph:?}"));
            }
            Ok(Some(statement)) => statements.push(statement),
            Ok(None) => return (statements, graphs),
            Err(error) => panic!("{error}: {}", String::from_utf8_lossy(document)),
        }
    }
}

/// Encode a random item with both, which refuse the same ones. Whether they
/// took a term of RDF 1.2.
fn encode_item(
    random: &mut Random,
    trig: bool,
    encoders: [(&mut TurtleEncoder, &mut Vec<u8>); 2],
) -> bool {
    let made = random.statement(trig);
    let inner = TripleView::new(made.subject, random.iri(), made.object);
    let directional =
        LiteralView::directional("x", LanguageView::new_unchecked("ar"), BaseDirection::Rtl);
    let (object, needs_rdf12) = match random.below(12) {
        0 => (ObjectView::Triple(NestedView::from(&inner)), true),
        1 => (ObjectView::Literal(directional), true),
        _ => (made.object, false),
    };
    let statement = TripleView::new(made.subject, made.predicate, object);
    let kind = random.below(8);
    let results = encoders.map(|(encoder, text)| match kind {
        0 if trig => encoder
            .encode_dataset_item(DatasetItemView::Graph(made.graph), text)
            .map(|()| false),
        1 => {
            encoder
                .begin_anonymous(made.graph, made.subject, made.predicate, text)
                .unwrap();
            let property = encoder.encode_property(made.predicate, object, text);
            encoder
                .begin_nested_anonymous(made.predicate, text)
                .unwrap();
            encoder.end_anonymous(text).unwrap();
            encoder.end_anonymous(text).unwrap();
            property.map(|()| needs_rdf12)
        }
        _ if trig => encoder
            .encode_dataset_item(QuadView::new(statement, made.graph), text)
            .map(|()| needs_rdf12),
        _ => encoder.encode_triple(statement, text).map(|()| needs_rdf12),
    });
    assert_eq!(results[0].is_ok(), results[1].is_ok());
    let [deferred, _] = results;
    deferred.unwrap_or(false)
}

/// The document is the one of an encoder that declares as it goes, and each
/// header fits all pieces up to there.
#[tokio::test]
async fn header_and_body_have_the_same_statements() {
    let mut with_generated = 0;
    for seed in 0..600 {
        let mut random = Random(seed);
        let version = [RdfVersion::V11, RdfVersion::V12][random.below(2)];
        let trig = random.below(2) == 0;
        let syntax = if trig { Syntax::TriG } else { Syntax::Turtle };
        let configured = configured(&mut random, version);
        let (mut deferred, mut body) = (configured().with_deferred_header(), Vec::new());
        let (mut usual, mut expected) = (configured(), Vec::new());
        let mut uses_rdf12 = false;
        let mut before = String::new();
        for _ in 0..3 {
            for _ in 0..random.below(20) {
                uses_rdf12 |= encode_item(
                    &mut random,
                    trig,
                    [(&mut deferred, &mut body), (&mut usual, &mut expected)],
                );
            }
            deferred.finish(&mut body).unwrap();
            usual.finish(&mut expected).unwrap();

            let header = deferred.header();
            assert_eq!(
                content(&document(&header, &body), syntax).await,
                content(&expected, syntax).await,
                "seed {seed}"
            );
            if header.announces_version() {
                assert!(uses_rdf12, "seed {seed}");
            }
            let mut declarations = Vec::new();
            header.encode(&mut declarations);
            let declarations = String::from_utf8(declarations)
                .unwrap()
                .replace("VERSION \"1.2\"\n", "");
            assert!(declarations.starts_with(&before), "seed {seed}");
            before = declarations;
            with_generated += usize::from(before.contains("PREFIX c:"));
        }
        let body = String::from_utf8(body).unwrap();
        assert!(!body.contains("PREFIX") && !body.contains("VERSION"));
    }
    assert!(with_generated > 100, "{with_generated}");
}

fn encoder(version: RdfVersion) -> TurtleEncoder {
    super::encoder(version)
        .with_known_prefixes(&known())
        .with_deferred_header()
}

fn text(header: &TurtleHeader) -> String {
    String::from_utf8(document(header, b"")).unwrap()
}

const A: IriView<'static> = IriView::new_unchecked("urn:e:a/a");
const B: IriView<'static> = IriView::new_unchecked("http://e.org/b#b");

#[test]
fn a_header_covers_everything_encoded_so_far() {
    let (mut encoder, mut body) = (encoder(RdfVersion::V12), Vec::new());
    assert_eq!(text(&encoder.header()), "");
    encoder.encode_triple(triple(B, B, B), &mut body).unwrap();
    // Also while the statement is open.
    let first = "PREFIX b: <http://e.org/b#>\n";
    assert_eq!(text(&encoder.header()), first);
    encoder.finish(&mut body).unwrap();
    assert_eq!(text(&encoder.header()), first);

    let inner = triple(A, A, A);
    let nested = TripleView::new(
        SubjectView::Iri(B),
        B,
        ObjectView::Triple(NestedView::from(&inner)),
    );
    encoder.encode_triple(nested, &mut body).unwrap();
    encoder.finish(&mut body).unwrap();
    assert_eq!(
        text(&encoder.header()),
        format!("VERSION \"1.2\"\n{first}PREFIX a: <urn:e:a/>\n")
    );
    assert_eq!(body, b"b:b b:b b:b .\nb:b b:b <<( a:a a:a a:a )>> .\n");
}

#[test]
fn a_refused_item_adds_nothing_to_the_header() {
    let (mut encoder, mut body) = (encoder(RdfVersion::V11), Vec::new());
    let inner = triple(A, A, A);
    let nested = TripleView::new(
        SubjectView::Iri(B),
        B,
        ObjectView::Triple(NestedView::from(&inner)),
    );
    let refused = encoder.encode_triple(nested, &mut body);
    assert!(matches!(refused, Err(WriteError::RequiresRdf12)));
    assert_eq!((text(&encoder.header()).as_str(), body.len()), ("", 0));

    let mut encoder = self::encoder(RdfVersion::V12).with_triple_nesting_limit(1);
    let deeper = TripleView::new(
        SubjectView::Iri(B),
        B,
        ObjectView::Triple(NestedView::from(&nested)),
    );
    assert!(encoder.encode_triple(deeper, &mut body).is_err());
    assert_eq!((text(&encoder.header()).as_str(), body.len()), ("", 0));
}

#[test]
fn names_in_anonymous_nodes_and_empty_graphs_are_declared() {
    let mut encoder = super::encoder(RdfVersion::V11)
        .with_generated_prefixes(3)
        .with_deferred_header();
    let mut body = Vec::new();
    let subject = SubjectView::Iri(IriView::new_unchecked("urn:s"));
    let predicate = IriView::new_unchecked("urn:p");
    encoder
        .begin_anonymous(GraphView::Default, subject, predicate, &mut body)
        .unwrap();
    encoder
        .encode_property(B, ObjectView::Iri(B), &mut body)
        .unwrap();
    encoder.end_anonymous(&mut body).unwrap();
    let graph = GraphView::Iri(IriView::new_unchecked("http://e.org/graphs/g"));
    encoder
        .encode_dataset_item(DatasetItemView::Graph(graph), &mut body)
        .unwrap();
    encoder.finish(&mut body).unwrap();
    let header = encoder.header();
    let labels: Vec<_> = header
        .prefixes()
        .iter()
        .map(|prefix| prefix.label().as_str())
        .collect();
    assert_eq!(labels, ["b", "graphs"]);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "<urn:s> <urn:p> [ b:b b:b ] .\nGRAPH graphs:g { }\n"
    );
}

#[test]
fn a_label_has_one_namespace() {
    let (mut encoder, mut body) = (encoder(RdfVersion::V11), Vec::new());
    encoder.encode_triple(triple(A, A, A), &mut body).unwrap();
    encoder
        .encode_prefix(&label("a"), &iri("urn:e:a/"), &mut body)
        .unwrap();
    let other = encoder.encode_prefix(&label("a"), &iri("urn:other/"), &mut body);
    assert!(matches!(other, Err(WriteError::InvalidPrefix)));
    // The label `b` is known, but nothing uses it yet.
    encoder
        .encode_prefix(&label("b"), &iri("urn:other/"), &mut body)
        .unwrap();
    encoder.encode_triple(triple(A, A, B), &mut body).unwrap();
    encoder.finish(&mut body).unwrap();
    assert_eq!(body, b"a:a a:a a:a , <http://e.org/b#b> .\n");
    assert_eq!(
        text(&encoder.header()),
        "PREFIX a: <urn:e:a/>\nPREFIX b: <urn:other/>\n"
    );
}

#[test]
fn prefixes_from_elsewhere_and_in_the_text_are_not_in_the_header() {
    let mut body = Vec::new();
    let mut elsewhere = super::encoder(RdfVersion::V12)
        .with_declared_prefixes(&known())
        .with_deferred_header();
    elsewhere.encode_triple(triple(A, A, A), &mut body).unwrap();
    assert_eq!(text(&elsewhere.header()), "");

    let mut usual = super::encoder(RdfVersion::V12).with_prefixes(&known());
    usual.encode_triple(triple(A, A, A), &mut body).unwrap();
    assert_eq!(text(&usual.header()), "");
}

#[tokio::test]
async fn the_writer_gives_the_header_at_the_end() {
    let mut writer =
        TurtleWriter::with_limits(Vec::new(), iri("urn:scope"), RdfVersion::V12, LIMITS)
            .with_deferred_header()
            .with_known_prefixes(&known())
            .with_generated_prefixes(1);
    let made_up = IriView::new_unchecked("http://e.org/orders/1");
    writer.write_triple(triple(B, B, made_up)).await.unwrap();
    writer.write_triple(triple(B, B, A)).await.unwrap();
    let (body, header) = writer.finish_with_header().await.unwrap();
    assert_eq!(
        String::from_utf8(document(&header, &body)).unwrap(),
        "PREFIX b: <http://e.org/b#>\n\
         PREFIX orders: <http://e.org/orders/>\n\
         PREFIX a: <urn:e:a/>\n\
         b:b b:b orders:1 , a:a .\n"
    );
}
