//! Triple terms deeper than the default limit, and the default itself.

mod nesting;

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use nesting::{
    DEFAULT_TRIPLES, Pieces, TRIPLES, default_reader, nest, read_all, reader, refused, triple_term,
};
use rdf_turtle_codec::{MemoryBudget, Nesting, RdfVersion, ReadLimits, Syntax, TurtleReader};

/// By default no term is deeper than the structural model decodes.
#[tokio::test]
async fn the_default_is_what_the_model_decodes() {
    assert_eq!(
        DEFAULT_TRIPLES,
        rdf_structural_model::MAX_TRIPLE_TERM_DEPTH.get()
    );
    let text = |levels| format!("<urn:s> <urn:p> {} .", triple_term(levels));
    let fits = text(DEFAULT_TRIPLES);
    read_all(&mut default_reader(fits.as_bytes()))
        .await
        .unwrap();
    let deeper = text(DEFAULT_TRIPLES + 1);
    refused(
        default_reader(deeper.as_bytes()),
        Nesting::Triples,
        DEFAULT_TRIPLES,
    )
    .await;
}

/// The most tokens a term can take, in every division of the input, between
/// statements that take few.
#[tokio::test]
async fn the_longest_terms_read_alike_in_any_pieces() {
    let open = "<<( [ ] <urn:p> ";
    let term = |levels| nest(levels, open, "\"é\"^^<urn:d>", " )>>");
    let few = "<urn:s> <urn:p> 1 , [] .";
    for levels in [33, 40, 64, 100, TRIPLES] {
        let deep = term(levels);
        let text = format!("{few} <urn:s> <urn:p> {deep} , 1 , {deep} ; a {deep} . {few} {few}");
        let expected = read_all(&mut reader(text.as_bytes())).await.unwrap();
        assert_eq!(expected.len(), 10);
        for size in [1, 7, 509, 1 << 16] {
            for budget in [512, 1 << 16] {
                let mut pieces = reader(Pieces::new(&text, size))
                    .with_memory_budget(MemoryBudget::new(budget))
                    .unwrap();
                let items = read_all(&mut pieces).await.unwrap();
                assert!(
                    items == expected,
                    "{levels}: reads of {size}, budget {budget}"
                );
            }
        }
        // The buffers of a deep document serve a shallow one.
        let mut first = reader(text.as_bytes());
        read_all(&mut first).await.unwrap();
        let mut second = TurtleReader::with_buffers(
            few.as_bytes(),
            Syntax::TriG,
            RdfVersion::V12,
            Iri::parse_owned("urn:scope".to_owned()).unwrap(),
            ReadLimits {
                token_bytes: NonZeroUsize::new(256).unwrap(),
                prefixes: 4,
            },
            first.into_buffers(),
        );
        assert_eq!(read_all(&mut second).await.unwrap().len(), 2);
    }
    // One level too many is reported, not waited for.
    let deeper = format!("<urn:s> <urn:p> {} .", term(TRIPLES + 1));
    refused(reader(deeper.as_bytes()), Nesting::Triples, TRIPLES).await;
    let endless = format!("<urn:s> <urn:p> {}", open.repeat(10_000));
    refused(reader(endless.as_bytes()), Nesting::Triples, TRIPLES).await;
    refused(
        default_reader(endless.as_bytes()),
        Nesting::Triples,
        DEFAULT_TRIPLES,
    )
    .await;
}
