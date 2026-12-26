//! The encoder appends what the writer writes.

use std::num::NonZeroUsize;

use iri_namespace::{PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{
    BlankNodeView, DatasetItemView, GraphView, IriView, LanguageView, LiteralView, ObjectView,
    QuadView, RdfVersion, ReadLimits, SubjectView, Syntax, TripleView, TurtleEncoder, TurtleReader,
    TurtleWriter, WriteError, WriterLimits,
};

const LIMITS: WriterLimits = WriterLimits {
    item_bytes: NonZeroUsize::new(4096).unwrap(),
    prefixes: 8,
};
const PREFIXES: [(&str, &str); 3] = [("", "urn:e:"), ("a", "urn:e:a/"), ("b", "http://e.org/b#")];
const IRIS: [&str; 7] = [
    "urn:e:x",
    "urn:e:a/y",
    "urn:e:a/y.z,",
    "http://e.org/b#z",
    "http://e.org/c#z",
    "http://e.org/d/z",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
];

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn label(text: &str) -> PrefixLabel<String> {
    PrefixLabel::try_new(text.to_owned()).unwrap()
}

fn known() -> PrefixMap {
    let mut prefixes = PrefixMap::default();
    for (prefix, namespace) in PREFIXES {
        prefixes.declare(label(prefix), iri(namespace)).unwrap();
    }
    prefixes
}

fn encoder(version: RdfVersion) -> TurtleEncoder {
    TurtleEncoder::new(iri("urn:scope"), version, LIMITS)
}

fn triple<'a>(subject: IriView<'a>, predicate: IriView<'a>, object: IriView<'a>) -> TripleView<'a> {
    TripleView::new(
        SubjectView::Iri(subject),
        predicate,
        ObjectView::Iri(object),
    )
}

/// The terms of a statement.
struct Made {
    graph: GraphView<'static>,
    subject: SubjectView<'static>,
    predicate: IriView<'static>,
    object: ObjectView<'static>,
}

impl Made {
    fn triple(&self) -> TripleView<'static> {
        TripleView::new(self.subject, self.predicate, self.object)
    }

    fn quad(&self) -> QuadView<'static> {
        QuadView::new(self.triple(), self.graph)
    }
}

/// The SplitMix64 generator: the same numbers in each run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((bits ^ (bits >> 31)) % limit as u64).unwrap()
    }

    fn iri(&mut self) -> IriView<'static> {
        IriView::new_unchecked(IRIS[self.below(IRIS.len())])
    }

    fn blank(&mut self) -> BlankNodeView<'static> {
        let scope = ["urn:scope", "urn:other"][self.below(2)];
        let label = ["n", "m"][self.below(2)];
        BlankNodeView::try_new(IriView::new_unchecked(scope), label).unwrap()
    }

    fn statement(&mut self, trig: bool) -> Made {
        let subject = match self.below(4) {
            0 => SubjectView::BlankNode(self.blank()),
            _ => SubjectView::Iri(self.iri()),
        };
        let object = match self.below(8) {
            0 => ObjectView::BlankNode(self.blank()),
            1 => ObjectView::Literal(LiteralView::string("a \"b\"\n\u{1}é")),
            2 => ObjectView::Literal(LiteralView::typed("1", self.iri()).unwrap()),
            3 => {
                let integer = "http://www.w3.org/2001/XMLSchema#integer";
                let integer = IriView::new_unchecked(integer);
                ObjectView::Literal(LiteralView::typed("12", integer).unwrap())
            }
            4 => ObjectView::Literal(LiteralView::language_tagged(
                "a",
                LanguageView::new_unchecked("en"),
            )),
            _ => ObjectView::Iri(self.iri()),
        };
        let graph = match self.below(6) {
            0 if trig => GraphView::Iri(self.iri()),
            1 if trig => GraphView::BlankNode(self.blank()),
            _ => GraphView::Default,
        };
        Made {
            graph,
            subject,
            predicate: self.iri(),
            object,
        }
    }
}

/// The options that change what a statement leaves behind.
fn configured(seed: u64) -> TurtleEncoder {
    let version = [RdfVersion::V11, RdfVersion::V12][(seed % 2) as usize];
    let encoder = encoder(version);
    match seed % 5 {
        0 => encoder,
        1 => encoder.with_known_prefixes(&known()),
        2 => encoder.with_generated_prefixes(3),
        3 => encoder.with_prefixes(&known()),
        _ => encoder.with_declared_prefixes(&known()),
    }
}

#[tokio::test]
async fn random_statements_are_encoded_as_they_are_written() {
    const BEFORE: &[u8] = b"# the caller's\n";
    for seed in 0..500 {
        let mut random = Random(seed);
        let (mut encoder, mut encoded) = (configured(seed), BEFORE.to_vec());
        let mut written = BEFORE.to_vec();
        let mut writer = TurtleWriter::with_encoder(&mut written, configured(seed));
        let trig = random.below(2) == 0;
        for _ in 0..60 {
            let made = random.statement(trig);
            match random.below(16) {
                0 => {
                    let (prefix, namespace) = PREFIXES[random.below(3)];
                    let (prefix, namespace) = (label(prefix), iri(namespace));
                    writer.write_prefix(&prefix, &namespace).await.unwrap();
                    encoder
                        .encode_prefix(&prefix, &namespace, &mut encoded)
                        .unwrap();
                }
                1 if trig => {
                    let graph = DatasetItemView::Graph(GraphView::Iri(random.iri()));
                    writer.write_dataset_item(graph).await.unwrap();
                    encoder.encode_dataset_item(graph, &mut encoded).unwrap();
                }
                2 => {
                    let Made {
                        graph,
                        subject,
                        predicate,
                        object,
                    } = made;
                    writer
                        .begin_anonymous(graph, subject, predicate)
                        .await
                        .unwrap();
                    writer.write_property(predicate, object).await.unwrap();
                    writer.begin_nested_anonymous(predicate).await.unwrap();
                    writer.end_anonymous().await.unwrap();
                    writer.end_anonymous().await.unwrap();
                    encoder
                        .begin_anonymous(graph, subject, predicate, &mut encoded)
                        .unwrap();
                    encoder
                        .encode_property(predicate, object, &mut encoded)
                        .unwrap();
                    encoder
                        .begin_nested_anonymous(predicate, &mut encoded)
                        .unwrap();
                    encoder.end_anonymous(&mut encoded).unwrap();
                    encoder.end_anonymous(&mut encoded).unwrap();
                }
                _ if trig => {
                    writer.write_dataset_item(made.quad()).await.unwrap();
                    encoder
                        .encode_dataset_item(made.quad(), &mut encoded)
                        .unwrap();
                }
                _ => {
                    writer.write_triple(made.triple()).await.unwrap();
                    encoder.encode_triple(made.triple(), &mut encoded).unwrap();
                }
            }
        }
        writer.finish().await.unwrap();
        encoder.finish(&mut encoded).unwrap();
        assert_eq!(
            String::from_utf8(written).unwrap(),
            String::from_utf8(encoded).unwrap(),
            "seed {seed}"
        );
    }
}

async fn items(document: &[u8], syntax: Syntax, version: RdfVersion) -> Vec<DatasetItem> {
    let limits = ReadLimits {
        token_bytes: LIMITS.item_bytes,
        prefixes: 100,
    };
    let mut reader = TurtleReader::new(document, syntax, version, iri("urn:read"), limits);
    let mut items = Vec::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if matches!(item, DatasetItem::Quad(_)) {
            items.push(item);
        }
    }
    items
}

/// Each piece by an encoder of its own, or several by one encoder.
#[tokio::test]
async fn pieces_make_one_document() {
    let known = known();
    for seed in 0..200 {
        let mut random = Random(seed);
        let version = [RdfVersion::V11, RdfVersion::V12][random.below(2)];
        let (trig, syntax) = match random.below(2) {
            0 => (false, Syntax::Turtle),
            _ => (true, Syntax::TriG),
        };
        let mut header = Vec::new();
        let mut first = encoder(version);
        for (prefix, namespace) in PREFIXES {
            first
                .encode_prefix(&label(prefix), &iri(namespace), &mut header)
                .unwrap();
        }
        first.finish(&mut header).unwrap();
        let (mut whole, mut joined) = (header.clone(), header);
        let mut one = encoder(version).with_declared_prefixes(&known);
        let mut other = encoder(version).with_declared_prefixes(&known);
        for _ in 0..60 {
            let made = random.statement(trig);
            one.encode_dataset_item(made.quad(), &mut whole).unwrap();
            if random.below(6) == 0 {
                other.finish(&mut joined).unwrap();
                if random.below(2) == 0 {
                    other = encoder(version).with_declared_prefixes(&known);
                }
            }
            other.encode_dataset_item(made.quad(), &mut joined).unwrap();
        }
        one.finish(&mut whole).unwrap();
        other.finish(&mut joined).unwrap();
        let read = items(&joined, syntax, version).await;
        assert_eq!(read.len(), 60);
        assert_eq!(read, items(&whole, syntax, version).await, "seed {seed}");
        let text = String::from_utf8(joined).unwrap();
        assert_eq!(text.matches("PREFIX").count(), PREFIXES.len());
        let announced = usize::from(version == RdfVersion::V12);
        assert_eq!(text.matches("VERSION").count(), announced);
        assert!(!text.contains("<urn:e:x>"), "{text}");
    }
}

#[test]
fn a_refused_item_leaves_the_text_as_it_was() {
    let long = format!("urn:{}", "x".repeat(4096));
    let [a, b] = ["urn:a", "urn:b"].map(IriView::new_unchecked);
    let mut text = vec![b'\n'; 10_000];
    let mut encoder = encoder(RdfVersion::V11);
    encoder.encode_triple(triple(a, a, a), &mut text).unwrap();
    let before = text.clone();
    let refused = triple(a, b, IriView::new_unchecked(&long));
    let error = encoder.encode_triple(refused, &mut text).unwrap_err();
    assert!(
        matches!(error, WriteError::Limit { limit: 4096 }),
        "{error}"
    );
    assert_eq!(text, before);
    let error = encoder
        .encode_prefix(&label("a"), &iri(&long), &mut text)
        .unwrap_err();
    assert!(
        matches!(error, WriteError::Limit { limit: 4096 }),
        "{error}"
    );
    assert_eq!(text, before);

    // It goes on as if the refused items were never there.
    encoder
        .begin_anonymous(GraphView::Default, SubjectView::Iri(a), b, &mut text)
        .unwrap();
    let open = text.clone();
    for refused in [
        encoder.encode_property(a, ObjectView::Iri(IriView::new_unchecked(&long)), &mut text),
        encoder.encode_triple(triple(a, a, a), &mut text),
        encoder.finish(&mut text),
    ] {
        assert!(refused.is_err());
        assert_eq!(text, open);
    }
    encoder.end_anonymous(&mut text).unwrap();
    encoder.finish(&mut text).unwrap();
    assert_eq!(
        String::from_utf8(text.split_off(10_000)).unwrap(),
        "<urn:a> <urn:a> <urn:a> ;\n    <urn:b> [ ] .\n"
    );
}

#[test]
fn declared_prefixes_keep_to_the_limit() {
    let limits = WriterLimits {
        prefixes: 1,
        ..LIMITS
    };
    let mut encoder = TurtleEncoder::new(iri("urn:scope"), RdfVersion::V12, limits)
        .with_declared_prefixes(&known());
    let mut text = Vec::new();
    let [x, z] = ["urn:e:x", "http://e.org/b#z"].map(IriView::new_unchecked);
    encoder.encode_triple(triple(x, x, z), &mut text).unwrap();
    encoder.finish(&mut text).unwrap();
    assert_eq!(text, b":x :x <http://e.org/b#z> .\n");
    assert_eq!(encoder.declared_prefixes().len(), 1);
}

#[test]
fn an_encoder_can_move_to_another_task() {
    fn sent<T: Send + 'static>(_: T) {}
    sent(encoder(RdfVersion::V11));
}
