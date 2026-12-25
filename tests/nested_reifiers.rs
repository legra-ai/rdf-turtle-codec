//! Reified triples and annotations inside one another: they nest their
//! reifiers, not the triple terms that are read.

mod nesting;

use std::{fmt::Write, num::NonZeroUsize};

use iri_rfc3987::Iri;
use nesting::{Pieces, default_reader, nest, read_all, refused, triple_term};
use rdf_structural_model::{DatasetItem, Term};
use rdf_turtle_codec::{
    DocumentPosition, MemoryBudget, Nesting, RdfVersion, ReadError, ReadLimits, Syntax,
    TurtleReader, TurtleWriter,
};

const NODES: usize = TurtleReader::<&[u8]>::DEFAULT_NESTING_LIMIT;
/// Half the 2 MiB a spawned thread has, to leave the caller room.
const STACK: usize = 1 << 20;

/// The documents that nest reifiers, each `levels` deep.
fn documents(levels: usize) -> [String; 4] {
    let innermost = "<< <urn:s> <urn:p> 1 >>";
    let outer = levels - 1;
    [
        format!("{} .", nest(outer, "<< <urn:s> <urn:p> ", innermost, " >>")),
        format!("{} .", nest(outer, "<< ", innermost, " <urn:p> 1 >>")),
        format!(
            "<urn:s> <urn:p> {} .",
            nest(outer, "<< <urn:s> <urn:p> ", innermost, " ~ >>")
        ),
        format!(
            "<urn:s> <urn:p> 1 {} .",
            nest(levels, "{| <urn:q> 2 ", "", " |}")
        ),
    ]
}

/// How many triple terms are inside one another in the object of `item`.
fn depth(item: &DatasetItem) -> usize {
    let DatasetItem::Quad(quad) = item else {
        panic!("only statements")
    };
    let mut object = quad.triple().object();
    let mut depth = 0;
    while let Term::Triple(triple) = object {
        object = triple.object();
        depth += 1;
    }
    depth
}

#[tokio::test]
async fn they_nest_deeper_than_triple_terms() {
    for text in documents(500) {
        let mut one = default_reader(text.as_bytes()).with_triple_nesting_limit(1);
        let items = read_all(&mut one).await.unwrap();
        assert_eq!(items.iter().map(depth).max(), Some(1));
        let links = items.iter().filter(|item| depth(item) == 1).count();
        assert_eq!(links, 500);
    }
}

/// Each reifier is linked before the triple around it is.
#[tokio::test]
async fn the_statements_come_from_the_inside_out() {
    let levels = 500;
    let mut text = "<urn:s> <urn:p> ".to_owned();
    text.push_str(&"<< <urn:s> <urn:p> ".repeat(levels));
    text.push('1');
    let mut expected = String::new();
    for level in 0..levels {
        write!(text, " ~ <urn:r{level}> >>").unwrap();
        let object = match level {
            0 => "1".to_owned(),
            _ => format!("<urn:r{}>", level - 1),
        };
        writeln!(
            expected,
            "<urn:r{level}> <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> \
             <<( <urn:s> <urn:p> {object} )>> ."
        )
        .unwrap();
    }
    text.push_str(" .");
    writeln!(expected, "<urn:s> <urn:p> <urn:r{}> .", levels - 1).unwrap();
    let items = read_all(&mut default_reader(text.as_bytes())).await;
    let expected = read_all(&mut default_reader(expected.as_bytes())).await;
    assert!(items.unwrap() == expected.unwrap());
}

#[tokio::test]
async fn they_count_with_property_lists_and_collections() {
    for open in [
        "<< ",
        "<< <urn:s> <urn:p> ",
        "{| <urn:q> 2 ",
        "{| <urn:q> [ <urn:p> 1 ",
        "{| <urn:q> ( << <urn:s> <urn:p> 1 >> ",
    ] {
        let start = if open.starts_with('{') {
            "<urn:s> <urn:p> 1 "
        } else {
            ""
        };
        let text = format!("{start}{}", open.repeat(NODES + 1));
        refused(default_reader(text.as_bytes()), Nesting::Nodes, NODES).await;
    }
    for limit in [1, 7, 40] {
        for text in documents(limit) {
            let mut fits = default_reader(text.as_bytes()).with_nesting_limit(limit);
            read_all(&mut fits).await.unwrap();
        }
        for text in documents(limit + 1) {
            let deeper = default_reader(text.as_bytes()).with_nesting_limit(limit);
            refused(deeper, Nesting::Nodes, limit).await;
        }
        let before = "<< ".repeat(limit);
        let text = format!("{before}<< <urn:s>");
        let mut deeper = default_reader(text.as_bytes()).with_nesting_limit(limit);
        read_all(&mut deeper).await.unwrap_err();
        assert_eq!(
            deeper.error_position(),
            Some(DocumentPosition::START.after(before.as_bytes()))
        );
    }
}

/// The grammar has only IRIs, blank nodes, literals and other triple terms
/// there.
#[tokio::test]
async fn triple_terms_contain_no_other_structures() {
    for inner in [
        "<< <urn:s> <urn:p> 1 >> <urn:p> 1",
        "<urn:s> <urn:p> << <urn:s> <urn:p> 1 >>",
        "<urn:s> <urn:p> [ <urn:p> 1 ]",
        "<urn:s> <urn:p> ( 1 )",
        "<urn:s> <urn:p> 1 {| <urn:p> 1 |}",
        "<urn:s> <urn:p> 1 ~ <urn:r>",
    ] {
        let text = format!("<urn:s> <urn:p> <<( {inner} )>> .");
        let result = read_all(&mut default_reader(text.as_bytes())).await;
        assert!(matches!(result, Err(ReadError::Syntax(_))), "{inner}");
    }
}

#[tokio::test]
async fn deep_reifiers_read_alike_in_any_pieces() {
    let object = format!("\"é\"@en , {}", triple_term(20));
    let annotated = nest(
        150,
        "~ <urn:r> {| <urn:q> << _:b <urn:p> \"x\"^^<urn:d> >> ",
        &format!("; <urn:o> {object}"),
        " |}",
    );
    let text = format!(
        "{} . <urn:s> <urn:p> 1 {annotated} , 2 .",
        nest(400, "<< << _:a <urn:p> 1 >> <urn:p> ", "3", " ~ _:r >>"),
    );
    let expected = read_all(&mut default_reader(text.as_bytes()))
        .await
        .unwrap();
    for size in [1, 7, 509, 4096] {
        for budget in [512, 1 << 16] {
            let mut pieces = default_reader(Pieces::new(&text, size))
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let items = read_all(&mut pieces).await.unwrap();
            assert!(items == expected, "reads of {size}, budget {budget}");
        }
    }
}

/// Whatever terms an open level holds, short names cannot make them take
/// unbounded memory.
#[tokio::test]
async fn open_levels_hold_bounded_text() {
    const LIMIT: usize = 4 << 20;
    // The outermost 64 levels do not count.
    let levels = 65 + LIMIT / 4000;
    for (start, open, inner, close) in [
        ("", "<< p:a <urn:p> ", "1", " >>"),
        ("", "<< <urn:s> p:a ", "1", " >>"),
        ("<urn:s> <urn:p> 1 ", "{| p:a 1 ", "", " |}"),
        ("<urn:s> <urn:p> 1 ", "{| <urn:q> p:a ", "", " |}"),
        ("<urn:s> <urn:p> 1 ", "{| <urn:q> \"\"^^p:a ", "", " |}"),
        (
            "<urn:s> <urn:p> 1 ",
            "{| <urn:q> <<( <urn:s> <urn:p> p:a )>> ",
            "",
            " |}",
        ),
        ("<urn:s> <urn:p> 1 ", "~ p:a {| <urn:q> 1 ", "", " |}"),
    ] {
        let read = |levels| async move {
            let namespace = format!("urn:{}", "x".repeat(4000));
            // Closed levels hold nothing, so the second statement fits too.
            let nested = format!("{start}{} .", nest(levels, open, inner, close));
            let text = format!("PREFIX p: <{namespace}> {nested} {nested}");
            let mut reader = TurtleReader::new(
                text.as_bytes(),
                Syntax::Turtle,
                RdfVersion::V12,
                Iri::parse_owned("urn:scope".to_owned()).unwrap(),
                ReadLimits {
                    token_bytes: NonZeroUsize::new(8192).unwrap(),
                    prefixes: 4,
                },
            );
            read_all(&mut reader).await.map(|_| ())
        };
        read(levels - 10).await.unwrap();
        match read(levels + 1).await {
            Err(ReadError::NestedTextLimit { limit }) => assert_eq!(limit, LIMIT),
            other => panic!("{open}: {other:?}"),
        }
    }
}

/// Levels take no stack: far more of them than the default fit half of a
/// 2 MiB stack, and the statements can be written with the default limits.
#[test]
fn thousands_of_levels_fit_a_small_stack() {
    const LEVELS: usize = 50_000;
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(async {
                    for text in documents(LEVELS) {
                        let mut deep =
                            default_reader(text.as_bytes()).with_nesting_limit(usize::MAX);
                        let mut writer = TurtleWriter::new(
                            Vec::new(),
                            Iri::parse_owned("urn:scope".to_owned()).unwrap(),
                            RdfVersion::V12,
                            NonZeroUsize::new(1 << 14).unwrap(),
                        );
                        let mut count = 0;
                        while let Some(lent) = deep.lend_item().await.unwrap() {
                            writer.write_dataset_item(&lent.item()).await.unwrap();
                            count += 1;
                        }
                        drop(deep);
                        let written = writer.finish().await.unwrap();
                        let again = read_all(&mut default_reader(&written[..])).await.unwrap();
                        assert_eq!(again.len(), count);
                        assert!(count >= LEVELS);
                        // A reader dropped with every level open.
                        let half = &text[..text.len() / 2];
                        let mut open =
                            default_reader(half.as_bytes()).with_nesting_limit(usize::MAX);
                        read_all(&mut open).await.unwrap_err();
                    }
                });
        })
        .unwrap()
        .join()
        .unwrap();
}
