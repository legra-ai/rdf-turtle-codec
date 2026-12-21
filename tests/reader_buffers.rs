//! A reader in reused buffers reads exactly as a fresh one does.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use iri_rfc3987::Iri;
use rdf_turtle_codec::{MemoryBudget, RdfVersion, ReadLimits, ReaderBuffers, Syntax, TurtleReader};

/// One document's configuration.
#[derive(Clone, Copy)]
struct Document<'a> {
    bytes: &'a [u8],
    scope: &'a str,
    base: Option<&'a str>,
    budget: usize,
    version: RdfVersion,
}

impl<'a> Document<'a> {
    fn new(text: &'a str, scope: &'a str, base: Option<&'a str>) -> Self {
        Self {
            bytes: text.as_bytes(),
            scope,
            base,
            budget: 2048,
            version: RdfVersion::V12,
        }
    }

    fn reader(&self, buffers: ReaderBuffers) -> TurtleReader<&'a [u8]> {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let limits = ReadLimits {
            token_bytes: NonZeroUsize::new(1 << 16).unwrap(),
            prefixes: 8,
        };
        let (scope, version) = (iri(self.scope), self.version);
        let reader =
            TurtleReader::with_buffers(self.bytes, Syntax::TriG, version, scope, limits, buffers)
                .with_memory_budget(MemoryBudget::new(self.budget))
                .unwrap();
        match self.base {
            Some(base) => reader.with_base(iri(base)).unwrap(),
            None => reader,
        }
    }

    /// The items of the document and how reading it ended.
    async fn read(&self, buffers: ReaderBuffers) -> (Vec<String>, String, ReaderBuffers) {
        let mut reader = self.reader(buffers);
        let mut items = Vec::new();
        let end = loop {
            match reader.next_item().await {
                Ok(Some(item)) => items.push(format!("{item:?}")),
                end => break format!("{end:?}"),
            }
        };
        (items, end, reader.into_buffers())
    }

    /// Reads in `buffers` and in fresh ones; both must agree.
    async fn reads_as_fresh(
        &self,
        buffers: ReaderBuffers,
        after: &str,
    ) -> (Vec<String>, String, ReaderBuffers) {
        let (items, end, used) = self.read(buffers).await;
        let (fresh, fresh_end, _) = self.read(ReaderBuffers::new()).await;
        assert_eq!((&items, &end), (&fresh, &fresh_end), "after {after}");
        (items, end, used)
    }

    /// Reads `self` and then `second` in the same buffers.
    async fn then(&self, second: &Document<'_>) -> (String, String) {
        let (_, _, buffers) = self.read(ReaderBuffers::new()).await;
        let (items, end, _) = second.reads_as_fresh(buffers, "the first document").await;
        (items.join("\n"), end)
    }
}

/// Repeated names, so that the reader remembers their IRIs.
const BODY: &str = "e:s e:p e:o , e:o , e:o ; e:p <r> , <r> , <r> .\n";

#[tokio::test]
async fn prefixes_bound_elsewhere_expand_anew() {
    let first = format!("@prefix e: <urn:one:> .\n{BODY}{BODY}");
    let second = format!("@prefix e: <urn:two:> .\n{BODY}{BODY}");
    let base = Some("urn:base:x");
    let (items, _) = Document::new(&first, "urn:first", base)
        .then(&Document::new(&second, "urn:second", base))
        .await;
    assert!(items.contains("\"two:p\"") && !items.contains("\"one:"));
}

#[tokio::test]
async fn undeclared_prefixes_and_absent_bases_stay_so() {
    let first = format!("@prefix e: <urn:one:> .\n@base <http://one.example/> .\n{BODY}{BODY}");
    let first = Document::new(&first, "urn:first", None);
    let (items, end) = first.then(&Document::new(BODY, "urn:second", None)).await;
    assert!(items.is_empty() && end.starts_with("Err"), "{end}");
    let relative = "<r> <r> <r> .\n<r> <r> <r> .\n";
    let (items, end) = first
        .then(&Document::new(relative, "urn:second", None))
        .await;
    assert!(items.is_empty() && end.starts_with("Err"), "{end}");
    let based = Document::new(relative, "urn:second", Some("http://two.example/"));
    let (items, _) = first.then(&based).await;
    assert!(items.contains("two.example") && !items.contains("one.example"));
}

#[tokio::test]
async fn blank_nodes_and_languages_belong_to_their_document() {
    let text = "_:b <urn:p> [ <urn:p> \"v\"@nl ] , \"w\"@en-GB , ( _:b [] ) .";
    let first = Document::new(text, "urn:first", None);
    let (items, end) = first.then(&Document::new(text, "urn:second", None)).await;
    assert_eq!(end, "Ok(None)");
    assert!(items.contains("path: \"second\"") && !items.contains("path: \"first\""));
}

#[tokio::test]
async fn a_document_that_stopped_anywhere_leaves_nothing_behind() {
    let first = "@prefix e: <urn:one:> . @base <http://one.example/> .\n\
        e:s a e:C ; e:p e:o , e:o , e:o , \"t\\u00FC\"@nl , 1.5 , '''long''' .\n\
        e:g { _:b e:p [ e:p ( e:a [ e:p e:o ] \"x\"^^e:d ) ] . }\n\
        <<e:s e:p e:o>> e:p <<( e:s e:p <<( e:s e:p e:o )>> )>> .\n\
        e:s e:p e:o ~ e:r {| e:p e:o ; e:q _:b |} .\n";
    let second = "PREFIX e: <urn:two:>\n<s> a e:C ; e:p e:o , e:o , e:o , \"v\"@nl .\n\
        _:b e:p [ e:p ( e:a [] \"x\"^^e:d ) ] .\n\
        e:s e:p <<( e:s e:p e:o )>> {| e:p e:o |} .";
    let later = Document::new(second, "urn:second", Some("http://two.example/"));
    let (_, end, _) = later.read(ReaderBuffers::new()).await;
    assert_eq!(end, "Ok(None)");
    for length in 0..=first.len() {
        let Some(cut) = first.get(..length) else {
            continue;
        };
        let cut = Document::new(cut, "urn:first", None);
        let (_, _, failed) = cut.read(ReaderBuffers::new()).await;
        let mut reader = cut.reader(ReaderBuffers::new());
        let _ = reader.next_item().await;
        for buffers in [failed, reader.into_buffers()] {
            later.reads_as_fresh(buffers, &length.to_string()).await;
        }
    }
}

#[tokio::test]
async fn buffers_move_between_budgets_and_past_large_tokens() {
    let long = "x".repeat(30_000);
    let text = format!("<urn:s> <urn:p> \"{long}\" , <urn:{long}> , <urn:{long}> .\n").repeat(3);
    let mut buffers = ReaderBuffers::new();
    for budget in [1 << 20, 512, 4096, 1 << 16, 2048] {
        let document = Document {
            budget,
            ..Document::new(&text, "urn:scope", None)
        };
        let (_, end, used) = document.reads_as_fresh(buffers, "another budget").await;
        assert_eq!(end, "Ok(None)");
        buffers = used;
    }
}

/// The Turtle and TriG files below `directory`.
fn fixtures(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(fixtures(&path));
        } else if path
            .extension()
            .is_some_and(|kind| kind == "ttl" || kind == "trig")
        {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[tokio::test]
async fn one_set_of_buffers_reads_the_w3c_suites_as_fresh_readers_do() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    let mut buffers = ReaderBuffers::new();
    let files = fixtures(&root);
    assert!(files.len() > 400, "only {} fixtures found", files.len());
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        for (version, budget) in [(RdfVersion::V11, 2048), (RdfVersion::V12, 512)] {
            let document = Document {
                bytes: &bytes,
                budget,
                version,
                ..Document::new("", "urn:scope", Some("http://w3c.example/doc"))
            };
            let after = path.display().to_string();
            buffers = document.reads_as_fresh(buffers, &after).await.2;
        }
    }
}
