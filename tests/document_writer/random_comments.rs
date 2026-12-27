//! No comment is lost or changes its place, wherever it stands.

use {
    super::support::Document,
    std::{
        pin::Pin,
        task::{Context, Poll},
    },
    tokio::io::{AsyncRead, ReadBuf},
};

/// A small generator, the same in every run.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 11).unwrap() % end
    }

    pub fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

/// Gives a few bytes at a time.
struct Trickle<'a>(&'a [u8], usize);

impl AsyncRead for Trickle<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let (now, later) = self.0.split_at(self.1.min(self.0.len()));
        buffer.put_slice(now);
        self.0 = later;
        Poll::Ready(Ok(()))
    }
}

/// Statements of every form, as tokens. A comment can stand between any two.
pub const STATEMENTS: [&str; 10] = [
    "ex:a ex:p [ ] , ex:c , _:lone .",
    "ex:a a ex:T , ex:U ; ex:p 1 , 2 ; ex:q \"x # y\" .",
    "ex:b ex:p [ ex:q 1 ; ex:r [ ex:q 2 ] ] , ex:c .",
    "ex:c ex:list ( 1 ex:a [ ex:p 3 ] ( 4 ) ) ; ex:p () .",
    "[ ex:p ex:b ; ex:q 5 ] ex:r 6 .",
    "( 7 8 ) ex:p 9 .",
    "[ ex:p 10 ] .",
    "_:x ex:p 11 . ex:a ex:r _:x . ex:b ex:r _:x .",
    "<< ex:a ex:p ex:b >> ex:q 12 .",
    "ex:d ex:p 13 {| ex:q 14 |} , <<( ex:a ex:p 15 )>> ~ ex:e ; .",
];

struct Source {
    header: String,
    statements: Vec<String>,
    end: String,
}

impl Source {
    fn new(random: &mut Random) -> Self {
        let mut number = 0;
        let mut statements = Vec::new();
        for _ in 0..=random.below(5) {
            let statement = STATEMENTS[random.below(STATEMENTS.len())];
            // At the end it would belong to the next one, or to the document.
            let mut text = Self::space(random, &mut number);
            let mut rest = statement.split(' ').peekable();
            while let Some(token) = rest.next() {
                text += token;
                // Inside a string no comment is possible.
                let is_open = token.starts_with('"') || token == "#";
                if !is_open && rest.peek().is_some() {
                    text += &Self::space(random, &mut number);
                } else {
                    text += " ";
                }
            }
            statements.push(text + "\n");
        }
        let mut header = String::new();
        for prefix in ["PREFIX ex: <http://ex.org/>", "PREFIX un: <http://un.org/>"] {
            header += &(Self::space(random, &mut number) + "\n" + prefix);
        }
        header += "\n";
        let end = Self::space(random, &mut number);
        Self {
            header,
            statements,
            end,
        }
    }

    fn space(random: &mut Random, number: &mut usize) -> String {
        if !random.chance(6) {
            return if random.chance(4) { "\n  " } else { " " }.to_owned();
        }
        *number += 1;
        let before = [" ", "\n", "\n\n", "\r\n "][random.below(4)];
        let after = ["\n", "\n\n", "\r\n"][random.below(3)];
        format!("{before}# {number} ü{after}")
    }

    fn text(&self) -> String {
        self.header.clone() + &self.statements.concat() + &self.end
    }
}

#[tokio::test]
async fn every_comment_is_kept_and_the_layout_is_stable() {
    let mut random = Random(0x5EED_CAFE);
    let mut comments = 0;
    for round in 0..1000 {
        let source = Source::new(&mut random).text();
        let document = Document::read(&source).await;
        // This checks the number of comments as well.
        let text = document.form_1().await;
        let again = Document::read(&text).await;
        assert_eq!(again.fingerprint(), document.fingerprint(), "{source}");
        assert_eq!(again.form_1().await, text, "round {round}:\n{source}");
        for (_, comment) in &document.notes {
            let line = format!("#{}\n", comment.text());
            assert_eq!(text.matches(&line).count(), 1, "{line}{text}");
        }
        comments += document.notes.len();
    }
    assert!(comments > 5000, "{comments}");
}

#[tokio::test]
async fn small_reads_give_the_same_places() {
    let mut random = Random(0xBEEF);
    for _ in 0..150 {
        let source = Source::new(&mut random).text();
        let whole = Document::read(&source).await;
        let input = Trickle(source.as_bytes(), 1 + random.below(7));
        let parts = Document::read_from(&source, input, "http://base.example/doc").await;
        assert_eq!(parts.notes, whole.notes, "{source}");
    }
}

/// What a comment belongs to does not depend on where the subject stands.
#[tokio::test]
async fn shuffled_statements_give_the_same_document() {
    let mut random = Random(0xD1CE);
    let mut checked = 0;
    while checked < 150 {
        let mut source = Source::new(&mut random);
        let document = Document::read(&source.text()).await;
        // The order of the source counts for two comments with one place.
        let mut places: Vec<_> = document.notes.iter().map(|(place, _)| place).collect();
        let count = places.len();
        places.sort_unstable_by_key(|place| format!("{place:?}"));
        places.dedup();
        if places.len() < count {
            continue;
        }
        let text = document.form_1().await;
        source.statements.reverse();
        // A comment above a statement that the source has twice is above the
        // subject once.
        let shuffled = Document::read(&source.text()).await;
        assert_eq!(shuffled.form_1().await, text, "{}", source.text());
        checked += 1;
    }
}

#[tokio::test]
async fn too_much_between_two_tokens_is_an_error() {
    use {
        iri_rfc3987::Iri,
        rdf_turtle_codec::{RdfVersion, ReadError, ReadLimits, Syntax, TurtleReader},
        std::num::NonZeroUsize,
    };
    let limit = NonZeroUsize::new(100_000).unwrap();
    let limits = ReadLimits {
        token_bytes: limit,
        prefixes: 8,
    };
    for (comments, is_error) in [(2, false), (20, true)] {
        let source = format!("#{}\n", "x".repeat(10_000)).repeat(comments) + "<a:a> <a:a> <a:a> .";
        let scope = Iri::parse_owned("urn:document".to_owned()).unwrap();
        let input = source.as_bytes();
        let mut reader = TurtleReader::new(input, Syntax::Turtle, RdfVersion::V11, scope, limits)
            .with_comments(limit);
        let item = reader.next_item().await;
        let is_limit = matches!(item, Err(ReadError::CommentLimit { limit: 100_000 }));
        assert_eq!(is_limit, is_error, "{item:?}");
        if !is_error {
            assert_eq!(reader.take_comments().len(), comments);
        }
    }
}
