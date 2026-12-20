use oxrdf::Quad as OxQuad;
use rdf_structural_model::DatasetItem;
use sophia_api::{quad::Spog, term::SimpleTerm};

use crate::{
    corpus::Corpus,
    newcomers::{Oxixml, Purrdf, RdfReader, TurtleSyntaxNext},
    ours::Ours,
    rio::Rio,
    rivals::{Oxttl, Sophia, TurtleSyntax},
    sink::ByteCounter,
};

/// The two document syntaxes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Turtle,
    TriG,
}

impl Format {
    pub fn text(self, corpus: &Corpus) -> &str {
        match self {
            Self::Turtle => corpus.turtle(),
            Self::TriG => corpus.trig(),
        }
    }
}

/// A comparable operation: every subject of one operation reads the same
/// text or writes the same statements.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Read(Format),
    Write(Format),
}

impl Operation {
    pub const ALL: [Self; 4] = [
        Self::Read(Format::Turtle),
        Self::Read(Format::TriG),
        Self::Write(Format::Turtle),
        Self::Write(Format::TriG),
    ];

    pub fn format(self) -> Format {
        match self {
            Self::Read(format) | Self::Write(format) => format,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Read(Format::Turtle) => "read-ttl",
            Self::Read(Format::TriG) => "read-trig",
            Self::Write(Format::Turtle) => "write-ttl",
            Self::Write(Format::TriG) => "write-trig",
        }
    }
}

/// The implementation under measurement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Library {
    Ours,
    /// Our reader's owned items (`next_item`), reads only.
    OursOwned,
    /// Our writer over views of oxrdf quads, writes only.
    OursViews,
    Oxttl,
    Rio,
    Sophia,
    TurtleSyntax,
    Oxixml,
    RdfReader,
    Purrdf,
    TurtleSyntaxNext,
}

impl Library {
    const ALL: [Self; 11] = [
        Self::Ours,
        Self::OursOwned,
        Self::OursViews,
        Self::Oxttl,
        Self::Rio,
        Self::Sophia,
        Self::TurtleSyntax,
        Self::Oxixml,
        Self::RdfReader,
        Self::Purrdf,
        Self::TurtleSyntaxNext,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ours => "rdf-turtle-codec",
            Self::OursOwned => "rdf-turtle-codec owned",
            Self::OursViews => "rdf-turtle-codec views",
            Self::Oxttl => "oxttl",
            Self::Rio => "rio_turtle",
            Self::Sophia => "sophia_turtle",
            Self::TurtleSyntax => "turtle-syntax",
            Self::Oxixml => "oxixml-turtle",
            Self::RdfReader => "rdf-reader",
            Self::Purrdf => "purrdf-rdf",
            Self::TurtleSyntaxNext => "turtle-syntax-next",
        }
    }

    pub fn side(self) -> &'static str {
        match self {
            Self::Ours | Self::OursOwned | Self::OursViews => "ours",
            _ => "competitor",
        }
    }

    /// turtle-syntax(-next) are Turtle readers only; owned items and the
    /// survey newcomers are measured for reads only.
    fn supports(self, operation: Operation) -> bool {
        match self {
            Self::TurtleSyntax | Self::TurtleSyntaxNext => {
                operation == Operation::Read(Format::Turtle)
            }
            Self::OursOwned | Self::Oxixml | Self::RdfReader | Self::Purrdf => {
                matches!(operation, Operation::Read(_))
            }
            Self::OursViews => matches!(operation, Operation::Write(_)),
            _ => true,
        }
    }
}

/// One measured (operation, library) pair.
#[derive(Clone, Copy)]
pub struct Subject {
    pub operation: Operation,
    pub library: Library,
}

/// The parsed statements a writer starts from, prepared outside the
/// measurement. Our async codec also gets its Tokio runtime here: like the
/// corpus, the runtime is caller infrastructure, not codec work.
pub enum Input {
    Text,
    OursText(Ours),
    Ours(Ours, Vec<DatasetItem>),
    OursViews(Ours, Vec<OxQuad>),
    Oxrdf(Vec<OxQuad>),
    SophiaTriples(Vec<[SimpleTerm<'static>; 3]>),
    SophiaQuads(Vec<Spog<SimpleTerm<'static>>>),
}

impl Input {
    fn statements(&self) -> usize {
        match self {
            Self::Text | Self::OursText(_) => 0,
            Self::Ours(_, quads) => quads.len(),
            Self::OursViews(_, quads) | Self::Oxrdf(quads) => quads.len(),
            Self::SophiaTriples(triples) => triples.len(),
            Self::SophiaQuads(quads) => quads.len(),
        }
    }
}

impl Subject {
    pub fn all() -> impl Iterator<Item = Self> {
        Operation::ALL.into_iter().flat_map(|operation| {
            Library::ALL
                .into_iter()
                .filter(move |library| library.supports(operation))
                .map(move |library| Self { operation, library })
        })
    }

    /// The subject chosen by its index in `all()` through `BENCH_SUBJECT`.
    pub fn from_env() -> Option<Self> {
        let index: usize = std::env::var("BENCH_SUBJECT").ok()?.parse().ok()?;
        Self::all().nth(index)
    }

    pub fn label(self) -> String {
        format!("{} {}", self.operation.name(), self.library.name())
    }

    pub fn prepare(self, corpus: &Corpus) -> Input {
        let Operation::Write(format) = self.operation else {
            return match self.library {
                Library::Ours | Library::OursOwned => Input::OursText(Ours::new()),
                _ => Input::Text,
            };
        };
        let text = format.text(corpus);
        match (self.library, format) {
            (Library::Ours, _) => {
                let ours = Ours::new();
                let quads = ours.quads(format, text);
                Input::Ours(ours, quads)
            }
            (Library::OursViews, _) => {
                Input::OursViews(Ours::new(), Ours::short_labels(Oxttl::quads(format, text)))
            }
            (Library::Oxttl | Library::Rio, _) => Input::Oxrdf(Oxttl::quads(format, text)),
            (Library::Sophia, Format::Turtle) => Input::SophiaTriples(Sophia::triples(text)),
            (Library::Sophia, Format::TriG) => Input::SophiaQuads(Sophia::quads(text)),
            (Library::TurtleSyntax, _) => unreachable!("turtle-syntax does not write"),
            (
                Library::OursOwned
                | Library::Oxixml
                | Library::RdfReader
                | Library::Purrdf
                | Library::TurtleSyntaxNext,
                _,
            ) => unreachable!("{} is measured for reads only", self.library.name()),
        }
    }

    /// Run once and return the statements read or written.
    pub fn execute(self, input: &Input, corpus: &Corpus) -> usize {
        match self.operation {
            Operation::Read(format) => self.read(format, input, format.text(corpus)),
            Operation::Write(format) => {
                self.write(format, input, ByteCounter::default()).bytes();
                input.statements()
            }
        }
    }

    /// Write once into memory and count the statements oxttl reads back, so
    /// every writer is checked to produce an equivalent document.
    pub fn verify(self, corpus: &Corpus) -> usize {
        let input = self.prepare(corpus);
        let format = self.operation.format();
        let output = self.write(format, &input, Vec::new());
        let text = std::str::from_utf8(&output).expect("UTF-8 output");
        Oxttl::read(format, text)
    }

    fn read(self, format: Format, input: &Input, text: &str) -> usize {
        match (self.library, input) {
            (Library::Ours, Input::OursText(ours)) => ours.read(format, text),
            (Library::OursOwned, Input::OursText(ours)) => ours.read_owned(format, text),
            (Library::Ours | Library::OursOwned, _) => {
                unreachable!("prepare supplies the runtime")
            }
            (Library::Oxttl, _) => Oxttl::read(format, text),
            (Library::Rio, _) => Rio::read(format, text),
            (Library::Sophia, _) => Sophia::read(format, text),
            (Library::TurtleSyntax, _) => TurtleSyntax::read(text),
            (Library::Oxixml, _) => Oxixml::read(format, text),
            (Library::RdfReader, _) => RdfReader::read(format, text),
            (Library::Purrdf, _) => Purrdf::read(format, text),
            (Library::TurtleSyntaxNext, _) => TurtleSyntaxNext::read(text),
            (Library::OursViews, _) => unreachable!("views are measured for writes only"),
        }
    }

    fn write<W: Sink>(self, format: Format, input: &Input, sink: W) -> W {
        match (self.library, input) {
            (Library::Ours, Input::Ours(ours, quads)) => ours.write(format, quads, sink),
            (Library::OursViews, Input::OursViews(ours, quads)) => {
                ours.write_views(format, quads, sink)
            }
            (Library::Oxttl, Input::Oxrdf(quads)) => Oxttl::write(format, quads, sink),
            (Library::Rio, Input::Oxrdf(quads)) => Rio::write(format, quads, sink),
            (Library::Sophia, Input::SophiaTriples(triples)) => {
                Sophia::write_triples(triples, sink)
            }
            (Library::Sophia, Input::SophiaQuads(quads)) => Sophia::write_quads(quads, sink),
            _ => unreachable!("prepare supplies the matching input"),
        }
    }

    /// Run once without a prepared input.
    pub fn run(self, corpus: &Corpus) -> usize {
        self.execute(&self.prepare(corpus), corpus)
    }
}

/// An output both the async and the blocking writers accept.
pub trait Sink: std::io::Write + tokio::io::AsyncWrite + Unpin {}

impl<W: std::io::Write + tokio::io::AsyncWrite + Unpin> Sink for W {}
