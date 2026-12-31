//! Construction and the two pull methods: the asynchronous shell around
//! the synchronous parse core.

use borrow_or_share::Bos;
use iri_rfc3987::Iri;
use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};
use rdf_structural_model::{
    BlankNodeId, BlankNodeLabel, BlankNodeOrigin, DatasetItem, DatatypeOrigin, DocumentPosition,
};
use tokio::io::AsyncRead;

use super::{
    Comments, Core, LentItem, ReadError, ReadLimits, ReaderBuffers, Syntax, TurtleReader, Window,
    core::{Halt, NestingLimits},
    emitted::Emitted,
    owned::IntoOwned,
};
use crate::RdfVersion;

impl<R: AsyncRead + Unpin> TurtleReader<R> {
    /// Bytes the reader buffers ahead of the parser by default. It grows
    /// beyond its memory budget only to hold the tokens of one parsing
    /// step, each within the token limit.
    pub const READ_AHEAD_BYTES: usize = Self::DEFAULT_MEMORY_BUDGET.bytes();
    /// The default memory budget, 2 KiB.
    pub const DEFAULT_MEMORY_BUDGET: MemoryBudget = Window::DEFAULT_BUDGET;
    /// The smallest memory budget, 512 bytes.
    pub const MINIMUM_MEMORY_BUDGET: MemoryBudget = Window::MINIMUM_BUDGET;
    /// How deep property lists, collections, reified triples and annotations
    /// may nest by default.
    pub const DEFAULT_NESTING_LIMIT: usize = NestingLimits::NODES;
    /// How deep triple terms may nest by default: as deep as
    /// `rdf-structural-model` decodes.
    pub const DEFAULT_TRIPLE_NESTING_LIMIT: usize = NestingLimits::DEFAULT_TRIPLES;
    /// How many bytes the prefixes and their namespaces may have together by
    /// default: 4 MiB.
    pub const DEFAULT_NAMESPACE_LIMIT: usize = Core::DEFAULT_NAMESPACE_LIMIT;
    /// The highest limit for triple terms: as deep as the N-Triples and
    /// RDF/XML codecs go.
    pub const MAX_TRIPLE_NESTING: usize = NestingLimits::MOST_TRIPLES;

    pub fn new(
        input: R,
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
    ) -> Self {
        Self::with_buffers(input, syntax, version, scope, limits, ReaderBuffers::new())
    }

    /// Read `input` in the allocations of an earlier reader, exactly as a
    /// new reader would. Set the base and the memory budget again: neither
    /// is part of the buffers.
    pub fn with_buffers(
        input: R,
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
        buffers: ReaderBuffers,
    ) -> Self {
        Self {
            source: input,
            window: Window::new(limits.token_bytes.get(), buffers.window),
            core: Core::new(syntax, version, scope, limits, buffers.core),
            emitted: None,
            failed_at: None,
            stopped: false,
        }
    }

    /// Set the bytes the input window may take. The budget changes speed
    /// and memory, never which items are read or when an item is returned.
    /// A window larger than 2 KiB starts at 2 KiB and doubles while reads
    /// fill it.
    ///
    /// It is *not* a cap on the reader's heap: longer tokens, the token
    /// queue, prefixes, open nested structures and held terms come on top,
    /// within the read limits.
    ///
    /// # Errors
    ///
    /// A budget below [`Self::MINIMUM_MEMORY_BUDGET`].
    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        self.window.set_budget(budget)?;
        Ok(self)
    }

    /// Tell the reader how many bytes the source is expected to deliver,
    /// such as a file's length, to size the first read within the budget.
    /// A wrong hint changes no item.
    pub fn with_length_hint(mut self, length: LengthHint) -> Self {
        self.window.set_hint(length);
        self
    }

    /// Allow `levels` property lists, collections, reified triples and
    /// annotations inside one another, counted together. The default is
    /// [`Self::DEFAULT_NESTING_LIMIT`].
    ///
    /// They take no stack. The heap grows with the levels that are open, by
    /// about 1 KB each: a level holds a few terms, such as a blank node and the
    /// predicate it is the object of. [`Self::with_nested_text_limit`] bounds
    /// their text.
    ///
    /// A reified triple inside another one gives it only its reifier, an IRI
    /// or a blank node, so the triple terms that are read do not nest.
    #[must_use]
    pub fn with_nesting_limit(mut self, levels: usize) -> Self {
        self.core.nesting_mut().nodes = levels;
        self
    }

    /// Allow `levels` triple terms inside one another. The default is
    /// [`Self::DEFAULT_TRIPLE_NESTING_LIMIT`].
    /// More than [`Self::MAX_TRIPLE_NESTING`] counts as that: values of the
    /// structural model own their parts, so copying, comparing and dropping
    /// them takes stack for every level.
    ///
    /// The limit holds for every term that is read. A reified or annotated
    /// triple is the triple term that its reifier reifies, so a triple term
    /// that is its object is one level deeper there.
    ///
    /// `rdf-structural-model` holds terms deeper than the default, but refuses
    /// to decode or walk them.
    #[must_use]
    pub fn with_triple_nesting_limit(mut self, levels: usize) -> Self {
        let levels = levels.min(Self::MAX_TRIPLE_NESTING);
        self.core.nesting_mut().triples = levels;
        self.window.allow_triple_terms(levels);
        self
    }

    /// Allow all prefixes and their namespaces `bytes` together. The default is
    /// [`Self::DEFAULT_NAMESPACE_LIMIT`]. More is a
    /// [`ReadError::NamespaceLimit`].
    ///
    /// A namespace counts as it is resolved: a relative one is about as long as
    /// the base, however short it is written. A prefix that is declared again
    /// counts once, with its last namespace.
    #[must_use]
    pub const fn with_namespace_limit(mut self, bytes: usize) -> Self {
        self.core.limit_namespaces(bytes);
        self
    }

    /// Allow an IRI that a prefix or the base makes longer than it is written
    /// `bytes`. More is a [`ReadError::TokenLimit`] with this limit. When the
    /// base itself is longer, every relative reference is a
    /// [`ReadError::BaseLimit`].
    ///
    /// An IRI that is written in full may always have
    /// [`ReadLimits::token_bytes`]. Without this any other may too, and a
    /// higher value than that has no effect.
    #[must_use]
    pub const fn with_resolved_iri_limit(mut self, bytes: usize) -> Self {
        self.core.limit_resolved(bytes);
        self
    }

    /// Allow the terms that open nested structures hold `bytes` together. The
    /// default is 4 MiB, or 32 times [`ReadLimits::token_bytes`] if that is
    /// more. More is a [`ReadError::NestedTextLimit`].
    ///
    /// These are the terms that a property list, a collection, a reified
    /// triple, an annotation or a triple term needs again when it closes, such
    /// as the subject and the predicate that it is the object of. IRIs count
    /// in full, also those that a prefixed name stands for.
    #[must_use]
    pub const fn with_nested_text_limit(mut self, bytes: usize) -> Self {
        self.core.nesting_mut().text = bytes;
        self
    }

    /// Drop the source and all state of its document, and keep the
    /// allocations for another one.
    pub fn into_buffers(self) -> ReaderBuffers {
        ReaderBuffers {
            window: self.window.into_buffers(),
            core: Some(self.core.into_buffers()),
        }
    }

    /// Set the base supplied by document retrieval before reading.
    pub fn with_base(mut self, base: Iri<String>) -> Result<Self, ReadError> {
        self.core.set_base(base)?;
        Ok(self)
    }

    /// The prefixes in force at this point of the document: each label, empty
    /// for the default prefix, with its resolved namespace, in the order the
    /// labels were first declared.
    ///
    /// After the last item these are the prefixes the document declares. A
    /// reader stopped by an error reports those declared before it.
    pub fn prefixes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.core
            .prefixes()
            .iter()
            .map(|binding| (binding.label().as_str(), binding.namespace().as_str()))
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

    /// Whether the document labelled `blank`, a node that this reader
    /// returned, or its syntax implied it.
    ///
    /// `_:x` is [`BlankNodeOrigin::Labelled`]. `[ ]`, a property list, a cell
    /// of a collection and a reifier without a name are
    /// [`BlankNodeOrigin::Anonymous`]. The reader gives these a label that no
    /// labelled node gets, so a node keeps its origin wherever it occurs,
    /// also in a triple term. The answer has no meaning for a node of
    /// another reader or one that was relabelled.
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::origin(blank.label())
    }

    /// Whether the document wrote the datatype of the literal in the item
    /// returned last, or its syntax implied it. `None` without a literal.
    ///
    /// `"a"^^xsd:string` is [`DatatypeOrigin::Written`]. `"a"`, `"a"@en`, `1`
    /// and `true` are [`DatatypeOrigin::Implied`]. RDF counts `"a"` and
    /// `"a"^^xsd:string` as one term, so the item itself cannot tell.
    ///
    /// The literal is the object, or the object of the innermost triple term:
    /// RDF has no other place for one, so a statement has one at most. The
    /// statement a reified triple stands for, the one that says what its
    /// reifier reifies, and each further object are items of their own.
    pub fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.emitted
            .as_ref()
            .and_then(|item| item.datatype_origin(&self.core.store))
    }

    /// The comments that were read so far: after the last item, all of them.
    pub const fn comments(&self) -> Comments {
        self.window.comments()
    }

    /// Where the item returned last is in the document: the byte offset and
    /// line of the last token that was read for it.
    ///
    /// For most statements that is the object, or its datatype or language,
    /// and not the `.`, `;` or `,` that follows. A statement whose object
    /// is `[ … ]`, `( … )` or a triple term is complete at the token after
    /// it, and that is its position. A statement that no token of its own
    /// stands for, such as an `rdf:rest`, has that of the token before. After the last item it is the end of
    /// the document, and after an error it is [`Self::error_position`].
    ///
    /// It is worked out when asked for, so reading costs nothing more.
    pub fn position(&self) -> DocumentPosition {
        self.failed_at.unwrap_or_else(|| self.window.item_place())
    }

    /// Where the document could not be read further: the byte offset and
    /// line of the token at which the last pull failed.
    ///
    /// `None` until a pull fails, and also when the source failed, since
    /// [`ReadError::Io`] says nothing about the document. A token that is
    /// itself malformed is reported by its first byte.
    pub fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }

    /// Run the core until it yields an item or the end, reading input when
    /// it runs out.
    ///
    /// When the window holds a whole step, the step runs as is. Otherwise
    /// the reader first takes what input is ready; if that is not enough,
    /// the step runs from a checkpoint, and a step that stalls is undone
    /// and run again after waiting for another token.
    async fn parse(&mut self) -> Result<Option<Emitted>, ReadError> {
        loop {
            if !self.window.ready() && self.window.scan_on() {
                continue;
            }
            let speculative = !self.window.ready();
            if speculative && self.window.refill_ready(&mut self.source).await {
                continue;
            }
            let checkpoint = speculative.then(|| self.core.checkpoint(&self.window));
            let parsed = self.core.parse_item(&mut self.window, speculative);
            if speculative && !matches!(parsed, Err(Halt::Stall)) {
                self.core.commit();
            }
            if !matches!(parsed, Err(Halt::Stall)) {
                self.core.place_comments(self.window.capture.as_deref_mut());
            }
            match parsed {
                Ok(item) => return Ok(item),
                Err(Halt::Error(error)) => {
                    self.failed_at = Some(self.window.failed_at());
                    return Err(*error);
                }
                Err(Halt::Pause) => {}
                Err(Halt::Stall) => {
                    let checkpoint =
                        checkpoint.expect("a step with all its tokens buffered does not stall");
                    self.core.restore(checkpoint, &mut self.window);
                    // It would stall again without another token.
                    let ahead = self.window.ahead();
                    while self.window.ahead() == ahead {
                        self.window.refill(&mut self.source).await?;
                    }
                }
            }
        }
    }
}
