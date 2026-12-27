//! Characters that nobody sees are written as codes.

use {
    super::{dataset::Dataset, support::Document},
    iri_rfc3987::Iri,
    rdf_canonical_form::InvisibleCharacters,
};

/// Every character of the list.
fn listed() -> Vec<char> {
    let listed: Vec<_> = ('\0'..=char::MAX)
        .filter(|character| InvisibleCharacters::contains(*character))
        .collect();
    assert_eq!(listed.len(), 32 + 33 + 1 + 2 + 5 + 1 + 4 + 1 + 3);
    listed
}

/// How Turtle has `character` in a string.
fn in_string(character: char, is_long: bool) -> String {
    match character {
        '\t' => "\\t".to_owned(),
        '\n' if is_long => "\n".to_owned(),
        '\r' => "\\r".to_owned(),
        '\u{8}' => "\\b".to_owned(),
        '\u{C}' => "\\f".to_owned(),
        other => code(other),
    }
}

fn code(character: char) -> String {
    format!("\\u{:04X}", u32::from(character))
}

/// Writes the document `source`, and checks that the result says the same and
/// is stable.
async fn form_1(source: &str) -> String {
    let document = Document::read(source).await;
    let text = document.form_1().await;
    let again = Document::read(&text).await;
    assert_eq!(again.fingerprint(), document.fingerprint(), "{text}");
    assert_eq!(again.form_1().await, text);
    text
}

#[tokio::test]
async fn in_strings() {
    for character in listed() {
        let code = code(character);
        let source = format!(
            "<urn:s> <urn:p> \"a{code}b\" , \"{code}\"@en , \"{code}{code}\"^^<urn:d> , \
             \"\"\"{code}\\n\"a{code}\"\"\"@en--rtl ."
        );
        let text = form_1(&source).await;
        let is_long = character == '\n';
        let quotes = if is_long { "\"\"\"" } else { "\"" };
        let short = in_string(character, is_long);
        let long = in_string(character, true);
        for expected in [
            format!("{quotes}a{short}b{quotes}"),
            format!("{quotes}{short}{quotes}@en"),
            format!("{quotes}{short}{short}{quotes}^^<urn:d>"),
            format!("\"\"\"{long}\n\"a{long}\"\"\"@en--rtl"),
        ] {
            assert!(text.contains(&expected), "{expected:?} in\n{text}");
        }
        assert!(character == '\n' || !text.contains(character));
    }
}

/// An IRI has no such character in a prefixed name, neither after the prefix
/// nor in the namespace.
#[tokio::test]
async fn in_iris() {
    let mut tried = 0;
    for character in listed() {
        if Iri::parse(format!("urn:{character}").as_str()).is_err() {
            continue;
        }
        tried += 1;
        let code = code(character);
        let source = format!(
            "PREFIX e: <http://e.org/> PREFIX f: <http://{code}.org/>\n\
             e:s e:p <http://e.org/a{code}b> , \"x\"^^<http://e.org/{code}> , f:o , \
             <<( e:s <http://e.org/{code}p> e:o )>> .\n\
             <http://e.org/{code}s> e:p e:o ."
        );
        let text = form_1(&source).await;
        for expected in [
            format!("<http://e.org/a{code}b>"),
            format!("\"x\"^^<http://e.org/{code}>"),
            format!("<http://{code}.org/o>"),
            format!("<<( e:s <http://e.org/{code}p> e:o )>>"),
            format!("\n<http://e.org/{code}s>\n"),
            "PREFIX e: <http://e.org/>".to_owned(),
        ] {
            assert!(text.contains(&expected), "{expected:?} in\n{text}");
        }
        assert!(!text.contains(character) && !text.contains("PREFIX f:"));

        let source = format!("GRAPH <http://e.org/{code}> {{ <urn:s> <urn:p> <urn:{code}> }}");
        let text = Dataset::read(&source).await.form_1().await;
        assert!(text.contains(&format!("<http://e.org/{code}>")), "{text}");
        assert!(text.contains(&format!("<urn:{code}>")), "{text}");
        assert_eq!(Dataset::read(&text).await.form_1().await, text);
    }
    assert_eq!(tried, 14);
}

/// Text needs these, although nobody sees them.
#[tokio::test]
async fn others_stay() {
    for character in [
        '\u{AD}', '\u{61C}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}',
    ] {
        let source = format!(
            "<http://e.org/{character}> <urn:p> \"a{character}\" , \"\"\"{character}\n\"\"\"@fa ."
        );
        let text = form_1(&source).await;
        assert_eq!(text.matches(character).count(), 3, "{text}");
        assert!(!text.contains("\\u"), "{text}");
    }
}

/// `\u` means nothing in a comment.
#[tokio::test]
async fn comments_stay() {
    let source = "# a\u{200B}b\n<urn:s> <urn:p> 1 . # \u{202E}c\n";
    let text = form_1(source).await;
    assert!(
        text.contains("# a\u{200B}b\n") && text.contains("# \u{202E}c"),
        "{text}"
    );
}
