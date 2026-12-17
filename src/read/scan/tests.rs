//! The inline ASCII name path agrees with the full name grammar.

use super::{Rest, Scan};

/// A comparable account of a scan outcome.
fn describe(scan: Scan) -> String {
    match scan {
        Scan::Token(lexeme, next) => format!(
            "{:?} {:?} mark {} escaped {} next {next}",
            lexeme.kind,
            lexeme.text(),
            lexeme.mark(),
            lexeme.escaped,
        ),
        Scan::More => "more".to_owned(),
        Scan::Fail(error) => format!("fail {error}"),
    }
}

fn rest(bytes: &[u8], eof: bool) -> Rest<'_> {
    Rest {
        bytes,
        at: 0,
        eof,
        limit: 64,
    }
}

#[test]
fn ascii_names_scan_as_the_grammar_does() {
    let names: &[&[u8]] = &[
        b"ex:a ",
        b"ex:a.",
        b"ex:a.b ",
        b"ex:a..b;",
        b"ex:a... ",
        b"ex:a:b:c,",
        b"ex:: ",
        b"ex:_x)",
        b"ex:0x]",
        b"ex: ",
        b"ex:.",
        b":a ",
        b": ",
        b"a ",
        b"true.",
        b"PREFIX ",
        b"ex.b:c ",
        b"e-x_1:y-z ",
        b"x:a-",
        b"x:a- ",
        b"x:a#",
        b"x:a\t",
        b"x:a<",
        b"x:a\"",
        b"a\"",
        b"a{",
        b"x:a{",
        b"x:a~",
        b"x:a|",
        b"x:a^",
        b"x:a(",
        b"x:a'",
        b"ex:a=",
        b"a=",
        b"ex:-a ",
        b"ex:a%41 ",
        b"ex:a\\- ",
        b"ex:\xc3\xa9 ",
        b"ex.:a ",
        b"ex. ",
    ];
    for &name in names {
        for eof in [false, true] {
            let rest = rest(name, eof);
            if let Some(fast) = rest.ascii_name() {
                assert_eq!(
                    describe(fast),
                    describe(rest.grammar_name()),
                    "{:?}",
                    String::from_utf8_lossy(name),
                );
            }
        }
    }
}

#[test]
fn ascii_names_leave_cut_names_to_the_grammar() {
    for name in [&b"ex:abc"[..], b"ex", b"ex:", b"ex:a.", b":"] {
        assert!(rest(name, false).ascii_name().is_none());
    }
}
