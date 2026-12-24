use {super::support::Document, rdf_structural_model::DocumentPosition, std::num::NonZeroU64};

#[tokio::test]
async fn comments_are_counted_and_the_first_has_a_place() {
    for (source, count, first) in [
        ("<urn:a> <urn:p> \"# no\" , <urn:b#c> .", 0, None),
        ("# one\n<urn:a> <urn:p> 1 . # two", 2, Some((0, 1))),
        (
            "\n<urn:a> <urn:p> # one # still one\n1 .\n#",
            2,
            Some((17, 2)),
        ),
    ] {
        let document = Document::read(source).await;
        assert_eq!(document.comments.count(), count, "{source}");
        let first =
            first.map(|(byte, line)| DocumentPosition::new(byte, NonZeroU64::new(line).unwrap()));
        assert_eq!(document.comments.first(), first, "{source}");
    }
}

/// A comment that spans several reads is one comment.
#[tokio::test]
async fn a_long_comment_counts_once() {
    let source = format!("# {}\n<urn:a> <urn:p> 1 .", "x".repeat(300_000));
    let document = Document::read(&source).await;
    assert_eq!(document.comments.count(), 1);
}
