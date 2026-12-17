use std::num::NonZeroUsize;

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use rdf_turtle_codec::{RdfVersion, ReadLimits, Syntax, TurtleReader, TurtleWriter, WriterLimits};
use tokio::runtime::Runtime;

use crate::subjects::{Format, Sink};

/// rdf-turtle-codec, driven through its async API on a current-thread
/// runtime.
pub struct Ours {
    runtime: Runtime,
}

impl Ours {
    const ITEM_BYTES: usize = 4096;
    const PREFIXES: [(&str, &str); 3] = [
        ("ex", "http://example.org/vocab#"),
        ("res", "http://example.org/resource/"),
        ("xsd", "http://www.w3.org/2001/XMLSchema#"),
    ];

    pub fn new() -> Self {
        Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("current-thread runtime"),
        }
    }

    fn limit() -> NonZeroUsize {
        NonZeroUsize::new(Self::ITEM_BYTES).expect("nonzero limit")
    }

    fn iri(value: &str) -> Iri<String> {
        Iri::parse_owned(value.to_owned()).expect("valid IRI")
    }

    fn reader(format: Format, text: &str) -> TurtleReader<&[u8]> {
        let syntax = match format {
            Format::Turtle => Syntax::Turtle,
            Format::TriG => Syntax::TriG,
        };
        TurtleReader::new(
            text.as_bytes(),
            syntax,
            RdfVersion::V11,
            Self::iri("urn:bench:document"),
            ReadLimits {
                token_bytes: Self::limit(),
                prefixes: Self::PREFIXES.len(),
            },
        )
    }

    /// Read with lent items, the reader's fast path.
    pub fn read(&self, format: Format, text: &str) -> usize {
        self.runtime.block_on(async {
            let mut reader = Self::reader(format, text);
            let mut statements = 0;
            while let Some(item) = reader.lend_item().await.expect("reads") {
                statements += usize::from(matches!(item, DatasetItem::Quad(_)));
            }
            statements
        })
    }

    /// Read with owned items.
    pub fn read_owned(&self, format: Format, text: &str) -> usize {
        self.runtime.block_on(async {
            let mut reader = Self::reader(format, text);
            let mut statements = 0;
            while let Some(item) = reader.next_item().await.expect("reads") {
                statements += usize::from(matches!(item, DatasetItem::Quad(_)));
            }
            statements
        })
    }

    /// The statements of a document, without graph declarations.
    pub fn quads(&self, format: Format, text: &str) -> Vec<DatasetItem> {
        self.runtime.block_on(async {
            let mut reader = Self::reader(format, text);
            let mut items = Vec::new();
            while let Some(item) = reader.next_item().await.expect("reads") {
                if matches!(item, DatasetItem::Quad(_)) {
                    items.push(item);
                }
            }
            items
        })
    }

    pub fn write<W: Sink>(&self, format: Format, items: &[DatasetItem], sink: W) -> W {
        self.runtime.block_on(async {
            let limits = WriterLimits {
                item_bytes: Self::limit(),
                prefixes: Self::PREFIXES.len(),
            };
            let mut writer = TurtleWriter::with_limits(
                sink,
                Self::iri("urn:bench:document"),
                RdfVersion::V11,
                limits,
            );
            for (label, namespace) in Self::PREFIXES {
                let label = PrefixLabel::try_new(label).expect("valid label");
                writer
                    .write_prefix(&label, &Self::iri(namespace))
                    .await
                    .expect("writes");
            }
            for item in items {
                match (format, item) {
                    (Format::Turtle, DatasetItem::Quad(quad)) => {
                        writer.write_triple(quad.triple()).await
                    }
                    (Format::TriG, item) => writer.write_dataset_item(item).await,
                    (Format::Turtle, DatasetItem::Graph(_)) => unreachable!("statements only"),
                }
                .expect("writes");
            }
            writer.finish().await.expect("complete")
        })
    }
}
