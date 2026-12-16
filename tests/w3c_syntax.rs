use std::{collections::BTreeMap, fmt::Write, num::NonZeroUsize, path::Path};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader};

#[tokio::test]
async fn pinned_w3c_syntax_report() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    let mut report = String::new();
    let mut counts = BTreeMap::new();
    for (suite, format, version, total) in [
        ("turtle11", Syntax::Turtle, RdfVersion::V11, 168),
        ("trig11", Syntax::TriG, RdfVersion::V11, 213),
        ("turtle12", Syntax::Turtle, RdfVersion::V12, 77),
        ("trig12", Syntax::TriG, RdfVersion::V12, 38),
    ] {
        let dir = fixtures.join(suite);
        let cases = std::fs::read_to_string(dir.join("cases.tsv")).unwrap();
        assert_eq!(cases.lines().count(), total, "{suite}");
        for row in cases.lines() {
            let [expected, filename, base] =
                row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            assert!(matches!(expected, "positive" | "negative"), "{row}");
            let input = std::fs::read(dir.join(filename))
                .unwrap_or_else(|e| panic!("{suite}/{filename}: {e}"));
            let base = Iri::parse_owned(base.to_owned()).unwrap();
            let mut reader = TurtleReader::new(
                input.as_slice(),
                format,
                version,
                base.clone(),
                ReadLimits {
                    token_bytes: NonZeroUsize::new(65_536).unwrap(),
                    prefixes: 256,
                },
            )
            .with_base(base)
            .unwrap();
            let (status, detail) = loop {
                match reader.next_item().await {
                    Ok(Some(_)) => continue,
                    Ok(None) if expected == "positive" => break ("pass", "-".to_owned()),
                    Ok(None) => break ("fail", "accepted negative case".to_owned()),
                    Err(
                        error @ (ReadError::Unsupported(_)
                        | ReadError::TokenLimit { .. }
                        | ReadError::PrefixLimit { .. }
                        | ReadError::NestingLimit { .. }),
                    ) => {
                        break ("unsupported", error.to_string());
                    }
                    Err(ReadError::Syntax(_) | ReadError::Name(_)) if expected == "negative" => {
                        break ("pass", "-".to_owned());
                    }
                    Err(error) => break ("fail", error.to_string()),
                }
            };
            *counts.entry((suite, status)).or_insert(0) += 1;
            writeln!(
                report,
                "{suite}\t{filename}\t{expected}\t{status}\t{detail}"
            )
            .unwrap();
        }
    }
    println!("{counts:?}");
    if report != include_str!("w3c/expected.tsv") {
        println!("REPORT START\n{report}REPORT END");
        panic!("pinned W3C syntax outcomes changed");
    }
}
