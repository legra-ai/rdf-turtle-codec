//! The total of the namespaces that the prefixes in force stand for.

use rdf_turtle_codec::{DocumentPosition, ReadError, TurtleReader};

use super::{KIB, MIB, in_pieces, long, read, reader};

const DEFAULT: usize = TurtleReader::<&[u8]>::DEFAULT_NAMESPACE_LIMIT;

/// Read `document` with a window that holds it whole and with one that does
/// not, and with room for `limit` bytes of namespaces.
async fn outcomes(document: &str, limit: usize) -> [(Result<usize, ReadError>, Option<u64>); 2] {
    let mut whole = reader(document).with_namespace_limit(limit);
    let mut pieces = in_pieces(document).with_namespace_limit(limit);
    let results = (read(&mut whole).await, read(&mut pieces).await);
    let at = |place: Option<DocumentPosition>| place.map(DocumentPosition::byte_offset);
    [
        (results.0, at(whole.error_position())),
        (results.1, at(pieces.error_position())),
    ]
}

async fn fits(document: &str, limit: usize) {
    for (result, _) in outcomes(document, limit).await {
        result.unwrap_or_else(|error| panic!("{limit} bytes for {document}: {error}"));
    }
}

/// `document` fits in `limit` bytes and not in one less, where the text that is
/// too much starts at `at`.
async fn takes(document: &str, limit: usize, at: usize) {
    fits(document, limit).await;
    for (result, place) in outcomes(document, limit - 1).await {
        assert!(
            matches!(result, Err(ReadError::NamespaceLimit { limit: given }) if given == limit - 1),
            "{document}: {result:?}"
        );
        assert_eq!(place, Some(at as u64), "{document}");
    }
}

#[tokio::test]
async fn labels_and_namespaces_count_together() {
    let document = "@prefix a: <urn:1> . PREFIX : <urn:2> prefix long: <urn:3> long:s a:p :o .";
    takes(document, 3 * 5 + 1 + 4, document.find("<urn:3>").unwrap()).await;
}

/// A namespace counts as long as it is, whatever is written.
#[tokio::test]
async fn relative_and_escaped_namespaces_count_in_full() {
    for (base, reference, resolved) in [
        ("http://e.org/a/b?q#f", "", "http://e.org/a/b?q"),
        ("http://e.org/a/b?q#f", "#x", "http://e.org/a/b?q#x"),
        ("http://e.org/a/b?q#f", "?x#y", "http://e.org/a/b?x#y"),
        ("http://e.org/a/b?q/r#f/g", "c/", "http://e.org/a/c/"),
        ("http://e.org/a/b?q#f", "/c", "http://e.org/c"),
        ("http://e.org/a/b?q#f", "//d.org/c", "http://d.org/c"),
        ("http://e.org", "c", "http://e.org/c"),
        ("http://e.org?q", "c", "http://e.org/c"),
        ("http://e.org", "?c", "http://e.org?c"),
        ("file:/a/b", "c", "file:/a/c"),
        ("urn:a", "#c", "urn:a#c"),
        ("http://e.org:", "c", "http://e.org:/c"),
        ("http://e.org/a/b/c", "../d", "http://e.org/a/d"),
        ("http://e.org/a/b/c", "./d", "http://e.org/a/b/d"),
        ("http://e.org/a/b/c", "d/../../e", "http://e.org/a/e"),
        ("http://e.org/a/b/c", "%2e%2E/d", "http://e.org/a/d"),
        ("http://e.org/a/../b", "c.d", "http://e.org/c.d"),
        (
            "http://e.org/a/b",
            "\\u0063\\U00000064",
            "http://e.org/a/cd",
        ),
        ("http://e.org/a/b", "\\u00E9", "http://e.org/a/é"),
        ("http://e.org/a/b", "urn:\\u0063", "urn:c"),
    ] {
        let document = format!("BASE <{base}> PREFIX p: <{reference}> p: p: p: .");
        let mut whole = reader(&document);
        read(&mut whole).await.unwrap();
        assert_eq!(
            whole.prefixes().next(),
            Some(("p", resolved)),
            "{base}, {reference}"
        );
        let at = document.find("p: <").unwrap() + 3;
        takes(&document, 1 + resolved.len(), at).await;
    }
}

/// Only a fragment resolves against a base whose path does not start with a
/// slash, so nothing has to be counted.
#[tokio::test]
async fn a_base_without_a_hierarchy_has_no_relative_namespaces() {
    // With the most bytes that the namespace would have.
    for (base, most) in [("urn:a", 5), ("urn:a/b", 7), ("urn:a?q", 5), ("x:", 3)] {
        let document = format!("BASE <{base}> PREFIX p: <c>");
        for (result, place) in outcomes(&document, 1 + most).await {
            assert!(matches!(result, Err(ReadError::Name(_))), "{result:?}");
            assert_eq!(place, Some(document.find("<c>").unwrap() as u64));
        }
    }
}

/// Only what is in force counts.
#[tokio::test]
async fn a_prefix_declared_again_makes_room() {
    let one = "PREFIX p: <urn:12345> ";
    let limit = 1 + "urn:12345".len();
    // The same namespace, a shorter one and one as long.
    fits(&one.repeat(100), limit).await;
    fits(&format!("{one} PREFIX p: <urn:1> {one}"), limit).await;
    fits(
        &format!("{one} PREFIX p: <urn:67890> {one} p:s p:p p:o ."),
        limit,
    )
    .await;
    // Another prefix finds the room that the first one gave back.
    let two = format!("{one} PREFIX p: <urn:1> PREFIX q: <u:> ");
    fits(&two, limit).await;
    takes(&two, limit, two.find('<').unwrap()).await;
}

#[tokio::test]
async fn the_token_limit_is_another_error() {
    // Longer than a token and not longer than all namespaces may be.
    let base = long("http://e.org/", MIB - 2);
    let document = format!("BASE <{base}> PREFIX p: <abc/>");
    for (result, place) in outcomes(&document, 4 * MIB).await {
        assert!(
            matches!(result, Err(ReadError::TokenLimit { limit: MIB })),
            "{result:?}"
        );
        assert_eq!(place, Some(document.find("<abc/>").unwrap() as u64));
    }
    // The base is no prefix.
    fits(&format!("BASE <{base}> PREFIX p: <urn:x>"), 6).await;
}

#[tokio::test]
async fn the_default_leaves_room_for_thousands_of_prefixes() {
    assert_eq!(DEFAULT, 4 * MIB);
    let declare = |count: usize| {
        let mut document = format!("BASE <{}>", long("http://e.org/", 4 * KIB - 10));
        for number in 0..count {
            document.push_str(&format!("PREFIX a{number:04}: <{number:04}/>"));
        }
        document
    };
    let each = 5 + 4 * KIB - 10 + 5;
    let most = DEFAULT / each;
    read(&mut reader(&declare(most))).await.unwrap();
    let error = read(&mut reader(&declare(most + 1))).await.unwrap_err();
    assert!(matches!(
        error,
        ReadError::NamespaceLimit { limit: DEFAULT }
    ));
    assert_eq!(
        error.to_string(),
        "prefixes and their namespaces exceed 4194304 bytes together"
    );
    read(&mut reader(&declare(most + 1)).with_namespace_limit(usize::MAX))
        .await
        .unwrap();
}
