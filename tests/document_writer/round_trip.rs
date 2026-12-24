//! What is written says the same as what was read, and formats to itself.

use {super::support::Document, std::path::Path};

async fn check(name: &str, source: &str, base: &str) {
    let document = Document::read_with_base(source, base).await;
    let text = document.form_1().await;
    let again = Document::read(&text).await;
    assert_eq!(
        again.fingerprint(),
        document.fingerprint(),
        "{name} says something else:\n{text}"
    );
    assert_eq!(again.form_1().await, text, "{name} is not stable");
    let mut reversed = document.clone();
    reversed.triples.reverse();
    assert_eq!(reversed.form_1().await, text, "{name} depends on order");
}

/// The positive tests of W3C, whose documents are in this repository.
#[tokio::test]
async fn w3c_documents() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    let mut documents = 0;
    for suite in ["turtle11", "turtle12", "eval/turtle11", "eval/turtle12"] {
        let folder = fixtures.join(suite);
        let cases = std::fs::read_to_string(folder.join("cases.tsv")).unwrap();
        for row in cases.lines() {
            let fields: Vec<_> = row.split('\t').collect();
            let name = match fields[0] {
                "negative" => continue,
                "positive" => fields[1],
                name => name,
            };
            let source = std::fs::read_to_string(folder.join(name)).unwrap();
            check(&format!("{suite}/{name}"), &source, fields[2]).await;
            documents += 1;
        }
    }
    println!("{documents} documents");
    assert!(documents > 300, "{documents}");
}

#[tokio::test]
async fn every_character_of_a_string_survives() {
    let all: String = (0..0x3000_u32)
        .chain(0xFE00..0x1_0100)
        .filter_map(char::from_u32)
        .collect();
    let quotes = ["\"", "\"\"", "\"\"\"", "a\"\"\"\"\"b", "\\\"", "\\"];
    for text in quotes.into_iter().chain([all.as_str()]) {
        for text in [text.to_owned(), format!("\n{text}"), format!("{text}\n")] {
            let mut document = Document::read("<urn:a> <urn:p> \"\" .").await;
            let (subject, predicate, _) = document.triples.remove(0).into_parts();
            let literal = rdf_structural_model::Literal::string(text.clone());
            document.triples.push(rdf_structural_model::Triple::new(
                subject,
                predicate,
                rdf_structural_model::Term::Literal(literal),
            ));
            let written = document.form_1().await;
            assert_eq!(Document::read(&written).await.triples, document.triples);
        }
    }
}

/// As deep as the ordering limits allow by default, on the stack of a test.
#[tokio::test]
async fn deep_nesting() {
    let depth = 500;
    let source = format!(
        "<urn:a> <urn:p> {} 1 {} .",
        "[ <urn:p> ".repeat(depth),
        "]".repeat(depth)
    );
    check("nested nodes", &source, "urn:base").await;
    let source = format!(
        "<urn:a> <urn:p> {}{} .",
        "( 1 ".repeat(depth),
        ")".repeat(depth)
    );
    check("nested lists", &source, "urn:base").await;
}
