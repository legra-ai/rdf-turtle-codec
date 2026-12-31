//! The parse core: a synchronous state machine over the scanned tokens.
//!
//! [`Core::parse_item`] runs over the tokens the [`Window`] holds and never
//! waits. Between steps all parsing state is in the core: the continuation
//! the next step resumes and one frame per open nested structure. When the
//! window may not hold all of a step's tokens, the reader saves a
//! [`checkpoint::Checkpoint`] first; a step that runs out of tokens then halts with
//! [`Halt::Stall`] and the reader restores the checkpoint, waits for input
//! and runs the step again.

mod annotation;
mod buffers;
mod checkpoint;
mod cursor;
mod drive;
mod literals;
mod names;
mod nesting;
#[cfg(not(feature = "document-writer"))]
mod no_sights;
mod prefixes;
mod resolution;
#[cfg(feature = "document-writer")]
mod sights;
mod statement;
mod terms;

pub(super) use buffers::CoreBuffers;
use iri_namespace::PrefixMap;
use iri_rfc3987::Iri;
pub(super) use nesting::NestingLimits;
use prefixes::PrefixTable;

#[cfg(feature = "document-writer")]
use super::trail::Trail;
use super::{ReadError, ReadLimits, StatementOrdinal, Syntax, emitted::Emitted, lexeme::Lexeme};
use crate::{
    RdfVersion,
    read_iris::IriMemory,
    read_store::{LanguageTags, TermId, TermStore, ViewContext},
    read_vocabulary::Vocabulary,
};

/// Why a step stopped without an item.
pub(super) enum Halt {
    /// The window ran out of tokens mid-step; the step must be undone.
    Stall,
    /// The window may not hold the next whole step; nothing was consumed.
    Pause,
    /// Boxed so that the results passed along every step stay small.
    Error(Box<ReadError>),
}

impl From<ReadError> for Halt {
    fn from(error: ReadError) -> Self {
        Self::Error(Box::new(error))
    }
}

/// What the next step resumes with. Terms are held in the core's
/// [`TermStore`]; every [`TermId`] here is one holder.
#[derive(Clone)]
enum Continuation {
    /// An annotated statement's triple and the reifier read so far.
    Annotation([TermId; 3], Option<TermId>),
    Predicate(TermId),
    /// A predicate after `;`, where the statement may also end.
    PredicateList(TermId),
    Object(TermId, TermId),
    ReturnValue(NestedParent, TermId),
    CollectionMember,
    CollectionRest,
    ReifiedSubject,
}

#[derive(Clone)]
enum NestedParent {
    Subject { optional_predicates: bool },
    Object(TermId, TermId),
    CollectionMember,
    ReifiedSubject,
    ReifiedObject(TermId, TermId),
}

#[derive(Clone)]
enum Frame {
    Annotation([TermId; 3]),
    Reified(NestedParent),
    PropertyList {
        blank: TermId,
        parent: NestedParent,
    },
    Collection {
        head: TermId,
        cell: TermId,
        parent: NestedParent,
    },
}

/// An open structure and the bytes of the terms it holds.
#[derive(Clone)]
struct Open {
    frame: Frame,
    bytes: usize,
}

/// The parsing state of one reader.
pub(super) struct Core {
    syntax: Syntax,
    version: RdfVersion,
    scope: Iri<String>,
    anonymous_count: u64,
    /// Statements and graph blocks started so far.
    statements: u64,
    limits: ReadLimits,
    /// The longest IRI that a prefix or the base makes longer than it is
    /// written.
    resolved_limit: usize,
    prefixes: PrefixTable,
    /// The open TriG graph block: `None` outside one, `Some(None)` for the
    /// default graph.
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    // bounded: one frame per open structure, up to the nesting limit.
    frames: Vec<Open>,
    nesting: NestingLimits,
    /// The bytes of the terms that the open structures hold.
    held_bytes: usize,
    vocabulary: &'static Vocabulary,
    pub(super) store: TermStore,
    iris: IriMemory,
    tags: LanguageTags,
    /// An annotation's opening token, taken as a statement's separator
    /// and read again by the annotation.
    pending: Option<Lexeme>,
    /// Scratch text for decoding escaped IRIs.
    scratch: String,
    /// What the comments belong to, for a caller that wants them.
    #[cfg(feature = "document-writer")]
    trail: Option<Box<Trail>>,
}

impl Core {
    pub(super) const DEFAULT_NAMESPACE_LIMIT: usize = PrefixTable::DEFAULT_LIMIT;

    pub(super) fn new(
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
        buffers: Option<CoreBuffers>,
    ) -> Self {
        let CoreBuffers {
            frames,
            store,
            scratch,
        } = buffers.unwrap_or_else(CoreBuffers::new);
        Self {
            syntax,
            version,
            scope,
            anonymous_count: 0,
            statements: 0,
            limits,
            resolved_limit: usize::MAX,
            prefixes: PrefixTable::new(),
            graph: None,
            next: None,
            frames,
            nesting: NestingLimits::new(limits.token_bytes),
            held_bytes: 0,
            vocabulary: Vocabulary::shared(),
            store,
            iris: IriMemory::new(),
            tags: LanguageTags::new(),
            pending: None,
            scratch,
            #[cfg(feature = "document-writer")]
            trail: None,
        }
    }

    /// Set the base supplied by document retrieval.
    pub(super) fn set_base(&mut self, base: Iri<String>) -> Result<(), ReadError> {
        self.check_iri_size(base.as_str())?;
        self.prefixes.set_base(base);
        self.store.table.invalidate();
        Ok(())
    }

    /// The bindings in force.
    pub(super) const fn prefixes(&self) -> &PrefixMap {
        self.prefixes.map()
    }

    /// Let the labels and namespaces of all prefixes have `bytes` together.
    pub(super) const fn limit_namespaces(&mut self, bytes: usize) {
        self.prefixes.set_limit(bytes);
    }

    /// Let an IRI that a prefix or the base makes longer have `bytes`.
    pub(super) const fn limit_resolved(&mut self, bytes: usize) {
        self.resolved_limit = bytes;
    }

    /// What a view of a held term needs besides the store.
    pub(super) fn view_context(&self) -> ViewContext<'_> {
        ViewContext {
            scope: &self.scope,
            vocabulary: self.vocabulary,
            tags: &self.tags,
        }
    }

    /// The statement or graph block started last. The parser stops at every
    /// item, so this is the one the last item came from.
    pub(super) fn statement_ordinal(&self) -> StatementOrdinal {
        StatementOrdinal::new(self.statements.saturating_sub(1))
    }

    /// Release the terms of an item the reader lent.
    pub(super) fn release_item(&mut self, item: Emitted) {
        item.release(&mut self.store);
    }

    fn release(&mut self, id: TermId) {
        self.store.release(id);
    }

    fn share(&mut self, id: &TermId) -> TermId {
        self.store.share(id)
    }
}
