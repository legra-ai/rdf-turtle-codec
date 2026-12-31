//! The total of the terms that open structures hold.

use std::{collections::BTreeSet, fmt::Write as _};

use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{DocumentPosition, ReadError, TurtleReader};

use super::{in_pieces, read, reader};

/// A namespace of 100 bytes, for names of 101.
fn prefix() -> String {
    format!("PREFIX p: <urn:{}>", "x".repeat(96))
}

/// `document` fits when open structures may hold `limit` bytes and not with
/// one less, where the token before `at` was one too many.
async fn takes(document: &str, limit: usize, at: usize) {
    let readers =
        |limit| [reader(document), in_pieces(document)].map(|r| r.with_nested_text_limit(limit));
    for mut reader in readers(limit) {
        read(&mut reader)
            .await
            .unwrap_or_else(|error| panic!("{limit} bytes for {document}: {error}"));
    }
    for mut reader in readers(limit - 1) {
        let result = read(&mut reader).await;
        assert!(
            matches!(result, Err(ReadError::NestedTextLimit { limit: given }) if given == limit - 1),
            "{document}: {result:?}"
        );
        let place = reader.error_position().map(DocumentPosition::byte_offset);
        assert_eq!(place, Some(at as u64), "{document}");
    }
}

/// Each level counts, from the first on.
#[tokio::test]
async fn every_open_structure_counts() {
    for levels in [1, 2, 63, 64, 65, 200] {
        let inner = levels - 1;
        for (start, open, value, close, limit) in [
            ("p:s p:p ", "[ p:p ", "3", " ]", 202 + 101 * inner),
            ("p:s p:p ", "( [ p:p ", "3", " ] )", 202 + 101 * inner),
            ("p:s p:p ", "<< p:s p:p ", "3", " >>", 202 * levels),
            // An annotation holds the whole triple, with its literal.
            ("p:s p:p 1 ", "{| p:p 2 ", "", " |}", 203 + 102 * inner),
        ] {
            let nested = format!("{}{value}{}", open.repeat(levels), close.repeat(levels));
            let document = format!("{} {start}{nested} .", prefix());
            // The innermost structure that something holds terms for.
            let at = match open.rfind('[') {
                // A member of a collection.
                Some(2) => document.rfind('(').unwrap(),
                Some(_) => document.rfind('[').unwrap(),
                None => document.rfind(&open[..2]).unwrap(),
            };
            takes(&document, limit, at).await;
        }
    }
}

/// Triple terms count while they are read, and not after.
#[tokio::test]
async fn triple_terms_count() {
    let prefix = prefix();
    for levels in [1, 2, 32] {
        let mut document = format!("{prefix} p:s p:p ");
        for _ in 0..levels {
            document.push_str("<<( p:s p:p ");
        }
        write!(document, "1{} .", " )>>".repeat(levels)).unwrap();
        let at = document.rfind("p:p").unwrap();
        // The second statement finds all the room again.
        let twice = format!("{document} {}", &document[prefix.len()..]);
        takes(&twice, 202 * levels, at).await;
    }
}

/// What closed gives its room back.
#[tokio::test]
async fn closed_structures_make_room() {
    let prefix = prefix();
    let one = "[ p:p [ p:p ( [ p:p 1 ] ) ] ]";
    let list = vec![one; 50].join(" , ");
    let document = format!("{prefix} p:s p:p {list} .");
    let at = document.find("[ p:p 1").unwrap() - 2;
    takes(&document, 202 + 2 * 101, at).await;
}

/// A long buffer goes when no term uses it, and a term in use keeps its text:
/// each level holds long names while others are read, and half of these are
/// written where a literal was.
#[tokio::test]
async fn long_terms_in_open_structures_keep_their_text() {
    let fill = "x".repeat(6000);
    let name = |number: usize| format!("urn:{number}/{fill}");
    let values = |number: usize| {
        [
            format!("\"{number} {fill}\""),
            format!("\"{number}\"^^<{}>", name(number)),
            format!("\"{number} {fill}\"@en"),
            format!("_:b{number}{fill}"),
            format!("<<( <{0}s> <{0}p> \"{number} {fill}\" )>>", name(number)),
        ]
    };
    let mut nested = String::new();
    let mut flat = String::new();
    let levels = 100;
    for number in 0..levels {
        let values = values(number).join(" , ");
        write!(nested, "[ <{0}> {values} ; <{0}> ", name(number)).unwrap();
        writeln!(flat, "_:n{number} <{0}> {values} .", name(number)).unwrap();
    }
    let document = format!("<urn:s> <urn:p> {nested} 1{} .", " ]".repeat(levels));
    let expected = literals_and_names(&mut reader(&flat)).await;
    for mut reader in [reader(&document), in_pieces(&document)] {
        let read = literals_and_names(&mut reader).await;
        assert!(expected.is_subset(&read));
    }
}

/// The predicates and objects of a document, without its anonymous nodes.
async fn literals_and_names(reader: &mut TurtleReader<&[u8]>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    while let Some(item) = reader.next_item().await.unwrap() {
        if let DatasetItem::Quad(quad) = item {
            let triple = quad.triple();
            found.insert(format!("{:?} {:?}", triple.predicate(), triple.object()));
        }
    }
    found
}
