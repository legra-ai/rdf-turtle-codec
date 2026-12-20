use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    num::NonZeroUsize,
    path::Path,
};

use iri_rfc3987::Iri;
use rdf_line_codec::{LineSyntax, RdfVersion as LineVersion, RecordReader};
use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term, Triple};
use rdf_turtle_codec::{
    LiteralStyle, RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader, TurtleWriter,
    WriterLimits,
};

#[tokio::test]
async fn pinned_w3c_evaluation_report() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c/eval");
    let mut report = String::new();
    for (suite, format, version, line_version, total) in [
        (
            "turtle11",
            Syntax::Turtle,
            RdfVersion::V11,
            LineVersion::V11,
            145,
        ),
        (
            "trig11",
            Syntax::TriG,
            RdfVersion::V11,
            LineVersion::V11,
            143,
        ),
        (
            "turtle12",
            Syntax::Turtle,
            RdfVersion::V12,
            LineVersion::V12,
            32,
        ),
        (
            "trig12",
            Syntax::TriG,
            RdfVersion::V12,
            LineVersion::V12,
            26,
        ),
    ] {
        let dir = fixtures.join(suite);
        let cases = std::fs::read_to_string(dir.join("cases.tsv")).unwrap();
        assert_eq!(cases.lines().count(), total, "{suite}");
        for row in cases.lines() {
            let [action, result, base] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            let input = std::fs::read(dir.join(action)).unwrap();
            let expected = std::fs::read(dir.join(result)).unwrap();
            let expected = read_reference(&expected, format, line_version)
                .await
                .unwrap_or_else(|error| panic!("{suite}/{result}: {error}"));
            let (status, detail) = match read_action(&input, format, version, base).await {
                Ok(actual) if same_dataset(&actual, &expected) => {
                    for style in [LiteralStyle::Shorthand, LiteralStyle::Quoted] {
                        let round_trip = round_trip_action(&input, format, version, base, style)
                            .await
                            .unwrap_or_else(|error| {
                                panic!("{suite}/{action} writer round-trip: {error}")
                            });
                        assert!(
                            same_dataset(&round_trip, &expected),
                            "{suite}/{action} writer round-trip differs from {result}"
                        );
                    }
                    ("pass", "-".to_owned())
                }
                Ok(_) => ("fail", "dataset differs".to_owned()),
                Err(
                    error @ (ReadError::Unsupported(_)
                    | ReadError::TokenLimit { .. }
                    | ReadError::PrefixLimit { .. }
                    | ReadError::NestingLimit { .. }),
                ) => ("unsupported", error.to_string()),
                Err(error) => ("fail", error.to_string()),
            };
            writeln!(report, "{suite}\t{action}\t{result}\t{status}\t{detail}").unwrap();
        }
    }
    if report != include_str!("w3c/eval/expected.tsv") {
        println!("REPORT START\n{report}REPORT END");
        panic!("pinned W3C evaluation outcomes changed");
    }
}

async fn read_action(
    input: &[u8],
    syntax: Syntax,
    version: RdfVersion,
    base: &str,
) -> Result<HashSet<Quad>, ReadError> {
    let mut reader = action_reader(input, syntax, version, base)?;
    // N-Quads can express graph names only on quads. Graph declaration
    // events, including empty named graphs, have dedicated reader tests.
    let mut quads = HashSet::new();
    while let Some(item) = reader.next_item().await? {
        if let DatasetItem::Quad(quad) = item {
            quads.insert(quad);
        }
    }
    Ok(quads)
}

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:actual".to_owned()).unwrap()
}

fn action_reader<'a>(
    input: &'a [u8],
    syntax: Syntax,
    version: RdfVersion,
    base: &str,
) -> Result<TurtleReader<&'a [u8]>, ReadError> {
    TurtleReader::new(
        input,
        syntax,
        version,
        scope(),
        ReadLimits {
            token_bytes: NonZeroUsize::new(65_536).unwrap(),
            prefixes: 256,
        },
    )
    .with_base(Iri::parse_owned(base.to_owned()).unwrap())
}

async fn round_trip_action(
    input: &[u8],
    syntax: Syntax,
    version: RdfVersion,
    base: &str,
    style: LiteralStyle,
) -> Result<HashSet<Quad>, Box<dyn std::error::Error>> {
    let mut reader = action_reader(input, syntax, version, base)?;
    let mut writer = TurtleWriter::with_limits(
        Vec::new(),
        scope(),
        version,
        WriterLimits {
            item_bytes: NonZeroUsize::new(131_072).unwrap(),
            prefixes: 2,
        },
    )
    .with_literal_style(style);
    for (prefix, namespace) in [
        ("", "http://example.org/"),
        ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ] {
        writer
            .write_prefix(
                &iri_namespace::PrefixLabel::try_new(prefix).unwrap(),
                &Iri::parse_owned(namespace.to_owned()).unwrap(),
            )
            .await?;
    }
    while let Some(item) = reader.next_item().await? {
        match (&item, syntax) {
            (DatasetItem::Quad(quad), Syntax::Turtle) if quad.graph() == &GraphName::Default => {
                writer.write_triple(quad.triple()).await?;
            }
            (_, Syntax::TriG) => writer.write_dataset_item(&item).await?,
            _ => panic!("Turtle source returned a named graph item"),
        }
    }
    let serialized = writer.finish().await?;
    Ok(read_action(
        &serialized,
        syntax,
        version,
        "https://serialization.invalid/",
    )
    .await?)
}

async fn read_reference(
    input: &[u8],
    syntax: Syntax,
    version: LineVersion,
) -> Result<HashSet<Quad>, Box<dyn std::error::Error>> {
    let parser = LineSyntax::new(
        Iri::parse_owned("urn:expected".to_owned()).unwrap(),
        version,
        32,
    );
    let mut records = RecordReader::new(input, NonZeroUsize::new(65_536).unwrap());
    let mut quads = HashSet::new();
    while let Some(record) = records.next_record().await? {
        let quad = match syntax {
            Syntax::Turtle => parser
                .parse_ntriple(record)?
                .map(|triple| Quad::new(triple, GraphName::Default)),
            Syntax::TriG => parser.parse_nquad(record)?,
        };
        quads.extend(quad);
    }
    Ok(quads)
}

fn same_dataset(actual: &HashSet<Quad>, expected: &HashSet<Quad>) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    let mut candidates: Vec<Vec<(&Quad, &Quad)>> = actual
        .iter()
        .map(|left| {
            expected
                .iter()
                .filter(|right| quad_matches(left, right, &mut BlankMapping::default()))
                .map(|right| (left, right))
                .collect()
        })
        .collect();
    candidates.sort_by_key(Vec::len);
    match_rows(&candidates, &BlankMapping::default())
}

#[derive(Clone, Default)]
struct BlankMapping<'a> {
    forward: HashMap<&'a BlankNodeId, &'a BlankNodeId>,
    image: HashSet<&'a BlankNodeId>,
}

impl<'a> BlankMapping<'a> {
    fn matches(&mut self, left: &'a BlankNodeId, right: &'a BlankNodeId) -> bool {
        if let Some(mapped) = self.forward.get(left) {
            return *mapped == right;
        }
        if !self.image.insert(right) {
            return false;
        }
        self.forward.insert(left, right);
        true
    }
}

fn match_rows<'a>(candidates: &[Vec<(&'a Quad, &'a Quad)>], mapping: &BlankMapping<'a>) -> bool {
    let Some((first, rest)) = candidates.split_first() else {
        return true;
    };
    first.iter().any(|(left, right)| {
        let mut next = mapping.clone();
        // Injective term mapping sends distinct left quads to distinct right
        // quads. Equal set sizes then ensure every right quad was matched.
        quad_matches(left, right, &mut next) && match_rows(rest, &next)
    })
}

fn quad_matches<'a>(left: &'a Quad, right: &'a Quad, mapping: &mut BlankMapping<'a>) -> bool {
    let graph_matches = match (left.graph(), right.graph()) {
        (GraphName::BlankNode(left), GraphName::BlankNode(right)) => mapping.matches(left, right),
        (left, right) => left == right,
    };
    graph_matches && triple_matches(left.triple(), right.triple(), mapping)
}

fn triple_matches<'a>(left: &'a Triple, right: &'a Triple, mapping: &mut BlankMapping<'a>) -> bool {
    if left.predicate() != right.predicate() {
        return false;
    }
    let subject_matches = match (left.subject(), right.subject()) {
        (Subject::BlankNode(left), Subject::BlankNode(right)) => mapping.matches(left, right),
        (left, right) => left == right,
    };
    subject_matches
        && match (left.object(), right.object()) {
            (Term::BlankNode(left), Term::BlankNode(right)) => mapping.matches(left, right),
            (Term::Triple(left), Term::Triple(right)) => triple_matches(left, right, mapping),
            (left, right) => left == right,
        }
}

#[tokio::test]
async fn compares_blank_node_identity_across_graphs_and_nested_terms() {
    let source = b"_:a { _:a <urn:p> <<( _:b <urn:q> _:a )>> . } _:b { _:a <urn:p> _:b . }";
    let expected = b"_:x <urn:p> <<( _:y <urn:q> _:x )>> _:x .\n_:x <urn:p> _:y _:y .";
    let actual = read_action(source, Syntax::TriG, RdfVersion::V12, "urn:base")
        .await
        .unwrap();
    let renamed = read_reference(expected, Syntax::TriG, LineVersion::V12)
        .await
        .unwrap();
    assert!(same_dataset(&actual, &renamed));

    let changed = b"_:x <urn:p> <<( _:y <urn:q> _:x )>> _:x .\n_:y <urn:p> _:y _:y .";
    let changed = read_reference(changed, Syntax::TriG, LineVersion::V12)
        .await
        .unwrap();
    assert!(!same_dataset(&actual, &changed));
}
