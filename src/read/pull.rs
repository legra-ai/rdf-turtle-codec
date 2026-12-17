//! Construction and the two pull methods: the asynchronous shell around
//! the synchronous parse core.

use iri_rfc3987::Iri;
use rdf_structural_model::DatasetItem;
use tokio::io::AsyncRead;

use super::{
    Core, LentItem, ReadError, ReadLimits, Syntax, TurtleReader, Window, core::Halt,
    emitted::Emitted, owned::IntoOwned,
};
use crate::RdfVersion;

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    /// Bytes the reader buffers ahead of the parser. It grows beyond this
    /// only to hold the tokens of one parsing step, each within the token
    /// limit.
    pub const READ_AHEAD_BYTES: usize = 2048;
    /// Maximum combined nesting of property lists, collections and triple terms.
    pub const MAX_NESTING_DEPTH: usize = Core::MAX_NESTING_DEPTH;

    pub fn new(
        input: R,
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
    ) -> Self {
        Self {
            source: input,
            window: Window::new(Self::READ_AHEAD_BYTES, limits.token_bytes.get()),
            core: Core::new(syntax, version, scope, limits),
            emitted: None,
            stopped: false,
        }
    }

    /// Set the base supplied by document retrieval before reading.
    pub fn with_base(mut self, base: Iri<String>) -> Result<Self, ReadError> {
        self.core.set_base(base)?;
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
            .map(|lent| lent.item().into_owned())
            .transpose()
    }

    /// Lend the next item, borrowed from the reader until the next pull.
    /// Only `None` confirms successful EOF.
    ///
    /// The handle is small; its terms live in slots the reader recycles, so
    /// no term is allocated once they are warm. The reader counts as stopped from
    /// this call until the pull succeeds, so a pull that fails or is
    /// dropped before completing stops it.
    pub async fn lend_item(&mut self) -> Result<Option<LentItem<'_>>, ReadError> {
        let stopped = std::mem::replace(&mut self.stopped, true);
        if stopped {
            return Err(ReadError::Stopped);
        }
        if let Some(previous) = self.emitted.take() {
            self.core.release_item(previous);
        }
        self.emitted = self.parse().await?;
        self.stopped = false;
        Ok(self
            .emitted
            .as_ref()
            .map(|item| LentItem::new(&self.core, item)))
    }

    /// Run the core until it yields an item or the end, reading input when
    /// it runs out.
    ///
    /// When the window holds a whole step, the step runs as is. Otherwise
    /// the reader first takes what input is ready; if that is not enough,
    /// the step runs from a checkpoint, and a step that stalls is undone
    /// and run again after waiting for more input.
    async fn parse(&mut self) -> Result<Option<Emitted>, ReadError> {
        loop {
            let speculative = !self.window.ready();
            if speculative && self.window.refill_ready(&mut self.source).await? {
                continue;
            }
            let checkpoint = speculative.then(|| self.core.checkpoint(&self.window));
            let parsed = self.core.parse_item(&mut self.window, speculative);
            if speculative && !matches!(parsed, Err(Halt::Stall)) {
                self.core.commit();
            }
            match parsed {
                Ok(item) => return Ok(item),
                Err(Halt::Error(error)) => return Err(*error),
                Err(Halt::Pause) => {}
                Err(Halt::Stall) => {
                    let checkpoint =
                        checkpoint.expect("a step with all its tokens buffered does not stall");
                    self.core.restore(checkpoint, &mut self.window);
                    self.window.refill(&mut self.source).await?;
                }
            }
        }
    }
}
