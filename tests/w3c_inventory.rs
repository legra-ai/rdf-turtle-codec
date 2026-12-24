//! Every test of the copied W3C manifests is in an inventory.

use std::{collections::BTreeSet, fs, path::Path};

/// The action files that `manifest` names.
fn actions(manifest: &str) -> BTreeSet<&str> {
    manifest
        .split("mf:action")
        .skip(1)
        .map(|rest| {
            let (_, rest) = rest.split_once('<').unwrap();
            rest.split_once('>').unwrap().0
        })
        .collect()
}

#[test]
fn no_manifest_entry_is_left_out() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    let read = |path: &str| {
        fs::read_to_string(fixtures.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    // The manifest, and the inventories its entries are in with the column
    // that names the action.
    for (manifest, inventories) in [
        ("turtle11", &[("turtle11", 1), ("eval/turtle11", 0)][..]),
        ("trig11", &[("trig11", 1), ("eval/trig11", 0)][..]),
        ("turtle12", &[("turtle12", 1)][..]),
        ("trig12", &[("trig12", 1)][..]),
        ("eval/turtle12", &[("eval/turtle12", 0)][..]),
        ("eval/trig12", &[("eval/trig12", 0)][..]),
    ] {
        let source = read(&format!("{manifest}/manifest.ttl"));
        let cases: Vec<_> = inventories
            .iter()
            .map(|(suite, column)| (read(&format!("{suite}/cases.tsv")), *column))
            .collect();
        let inventoried: BTreeSet<&str> = cases
            .iter()
            .flat_map(|(rows, column)| {
                rows.lines()
                    .map(|row| row.split('\t').nth(*column).unwrap())
            })
            .collect();
        assert_eq!(actions(&source), inventoried, "{manifest}");
    }
}
