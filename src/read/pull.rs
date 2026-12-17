//! Construction and the two pull methods.

use iri_namespace::{PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use tokio::io::AsyncRead;

use super::{ReadError, ReadLimits, Syntax, TurtleReader, owned::IntoOwned};
use crate::{
    RdfVersion,
    read_iris::IriMemory,
    read_lexer::Lexer,
    read_store::{LanguageTags, TermStore, ViewContext},
    read_vocabulary::Vocabulary,
};

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    pub const READ_AHEAD_BYTES: usize = 1024;
    /// Maximum combined nesting of property lists, collections and triple terms.
    pub const MAX_NESTING_DEPTH: usize = 32;

    pub fn new(
        input: R,
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
    ) -> Self {
        Self {
            lexer: Lexer::new(input, Self::READ_AHEAD_BYTES, limits.token_bytes.get()),
            syntax,
            version,
            scope,
            anonymous_count: 0,
            limits,
            // Turtle and TriG allow a later directive to rebind a label.
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            graph: None,
            next: None,
            frames: Vec::new(),
            lookahead: None,
            vocabulary: Vocabulary::new(),
            store: TermStore::new(),
            iris: IriMemory::new(),
            tags: LanguageTags::new(),
            emitted: None,
            stopped: false,
        }
    }

    /// Set the base supplied by document retrieval before reading.
    pub fn with_base(mut self, base: Iri<String>) -> Result<Self, ReadError> {
        self.check_iri_size(base.as_str())?;
        self.prefixes.set_base(Some(base));
        Ok(self)
    }

    /// Return the next item as an owned value. Only `None` confirms
    /// successful EOF.
    ///
    /// The reader counts as stopped from this call until the pull succeeds,
    /// so a pull that fails or is dropped before completing stops it.
    pub async fn next_item(&mut self) -> Result<Option<DatasetItem>, ReadError> {
        self.lend_item()
            .await?
            .map(IntoOwned::into_owned)
            .transpose()
    }

    /// Lend the next item, borrowed from the reader until the next pull.
    /// Only `None` confirms successful EOF.
    ///
    /// Its text lives in buffers the reader recycles, so no term is
    /// allocated once they are warm. The reader counts as stopped from
    /// this call until the pull succeeds, so a pull that fails or is
    /// dropped before completing stops it.
    pub async fn lend_item(&mut self) -> Result<Option<DatasetItem<&str>>, ReadError> {
        let stopped = std::mem::replace(&mut self.stopped, true);
        if stopped {
            return Err(ReadError::Stopped);
        }
        if let Some(previous) = self.emitted.take() {
            previous.release(&mut self.store, &mut self.lexer.pool);
        }
        self.emitted = self.parse_item().await?;
        self.stopped = false;
        let cx = ViewContext {
            scope: &self.scope,
            vocabulary: &self.vocabulary,
            tags: &self.tags,
        };
        Ok(self
            .emitted
            .as_ref()
            .map(|item| item.view(&self.store, &cx)))
    }
}


