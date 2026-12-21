//! The ways to read a document.

use std::hint::black_box;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_turtle_codec::{
    LengthHint, MemoryBudget, RdfVersion, ReadLimits, ReaderBuffers, Syntax, TurtleReader,
};
use tokio::io::AsyncRead;

use crate::files::Document;

/// How a reader is opened for each document.
#[derive(Clone, Copy)]
pub struct Subject {
    pub label: &'static str,
    pub budget: MemoryBudget,
    /// Hand the buffers from document to document.
    pub reused: bool,
    /// Pass the file's length.
    pub hinted: bool,
    /// Read a file within the budget at once and parse it from memory.
    pub whole: bool,
}

impl Subject {
    pub const NEW: Self = Self {
        label: "new",
        budget: TurtleReader::<&[u8]>::DEFAULT_MEMORY_BUDGET,
        reused: false,
        hinted: false,
        whole: false,
    };
    pub const REUSED: Self = Self {
        label: "reused",
        reused: true,
        ..Self::NEW
    };
    const LARGE: Self = Self {
        label: "reused, 64 KiB",
        budget: MemoryBudget::new(64 * 1024),
        ..Self::REUSED
    };
    /// Every way to read many files, in report order.
    pub const FILES: [Self; 5] = [
        Self::NEW,
        Self::REUSED,
        Self::LARGE,
        Self {
            label: "reused, 64 KiB, hint",
            hinted: true,
            ..Self::LARGE
        },
        Self {
            label: "reused, 64 KiB, whole",
            whole: true,
            ..Self::LARGE
        },
    ];

    /// The default reader with another budget.
    pub const fn budgeted(bytes: usize) -> Self {
        Self {
            label: "budget",
            budget: MemoryBudget::new(bytes),
            ..Self::NEW
        }
    }

    /// Reads one document to its end; returns its statements.
    pub async fn read<R: AsyncRead + Unpin>(
        self,
        source: R,
        length: usize,
        buffers: &mut ReaderBuffers,
    ) -> usize {
        let scope = Iri::parse_owned("urn:bench:document".to_owned()).expect("valid IRI");
        let limits = ReadLimits {
            token_bytes: NonZeroUsize::new(4096).expect("nonzero limit"),
            prefixes: 8,
        };
        let mut reader = TurtleReader::with_buffers(
            source,
            Syntax::Turtle,
            RdfVersion::V11,
            scope,
            limits,
            std::mem::take(buffers),
        )
        .with_memory_budget(self.budget)
        .expect("a budget the reader accepts");
        if self.hinted {
            reader = reader.with_length_hint(LengthHint::new(length as u64));
        }
        let mut statements = 0;
        while let Some(item) = reader.lend_item().await.expect("valid Turtle") {
            black_box(&item);
            statements += usize::from(item.is_quad());
        }
        if self.reused {
            *buffers = reader.into_buffers();
        }
        statements
    }

    /// Opens and reads one file through `tokio::fs`.
    pub async fn read_file(self, document: &Document, buffers: &mut ReaderBuffers) -> usize {
        if self.whole && document.length <= self.budget.bytes() {
            // bounded: the file's length was checked above.
            let content = tokio::fs::read(&document.path).await.expect("readable");
            return self
                .read(content.as_slice(), document.length, buffers)
                .await;
        }
        let file = tokio::fs::File::open(&document.path)
            .await
            .expect("readable");
        self.read(file, document.length, buffers).await
    }
}
