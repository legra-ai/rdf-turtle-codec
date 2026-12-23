//! The parse core: a synchronous state machine over the scanned tokens.
//!
//! [`Core::parse_item`] runs over the tokens the [`Window`] holds and never
//! waits. Between steps all parsing state is in the core: the continuation
//! the next step resumes and one frame per open nested structure. When the
//! window may not hold all of a step's tokens, the reader saves a
//! [`Checkpoint`] first; a step that runs out of tokens then halts with
//! [`Halt::Stall`] and the reader restores the checkpoint, waits for input
//! and runs the step again.

mod annotation;
mod buffers;
mod cursor;
mod drive;
mod literals;
mod names;
mod statement;
mod terms;

pub(super) use buffers::CoreBuffers;
use iri_namespace::{PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;

use super::{
    ReadError, ReadLimits, StatementOrdinal, Syntax, emitted::Emitted, lexeme::Lexeme,
    window::LexemePosition,
};
use crate::{
    RdfVersion,
    read::window::Window,
    read_iris::IriMemory,
    read_store::{LanguageTags, StoreCheckpoint, TermId, TermStore, ViewContext},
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

/// The parsing state of one reader.
pub(super) struct Core {
    syntax: Syntax,
    version: RdfVersion,
    scope: Iri<String>,
    anonymous_count: u64,
    /// Statements and graph blocks started so far.
    statements: u64,
    limits: ReadLimits,
    prefixes: PrefixMap,
    /// The open TriG graph block: `None` outside one, `Some(None)` for the
    /// default graph.
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    // bounded: at most `MAX_NESTING_DEPTH` frames.
    frames: Vec<Frame>,
    vocabulary: Vocabulary,
    pub(super) store: TermStore,
    iris: IriMemory,
    tags: LanguageTags,
    /// An annotation's opening token, taken as a statement's separator
    /// and read again by the annotation.
    pending: Option<Lexeme>,
    /// Scratch text for decoding escaped IRIs.
    scratch: String,
}

/// The core's state before a step, to return to if the step stalls.
pub(super) struct Checkpoint {
    anonymous_count: u64,
    statements: u64,
    prefixes: PrefixMap,
    graph: Option<Option<TermId>>,
    next: Option<Continuation>,
    frames: Vec<Frame>,
    store: StoreCheckpoint,
    iris: IriMemory,
    pending: Option<Lexeme>,
    position: LexemePosition,
}

impl Core {
    /// Maximum combined nesting of property lists, collections and triple terms.
    pub(super) const MAX_NESTING_DEPTH: usize = 32;

    pub(super) fn new(
        syntax: Syntax,
        version: RdfVersion,
        scope: Iri<String>,
        limits: ReadLimits,
        buffers: Option<CoreBuffers>,
    ) -> Self {
        let CoreBuffers {
            frames,
            vocabulary,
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
            // Turtle and TriG allow a later directive to rebind a label.
            prefixes: PrefixMap::new(RedeclarationPolicy::Replace),
            graph: None,
            next: None,
            frames,
            vocabulary,
            store,
            iris: IriMemory::new(),
            tags: LanguageTags::new(),
            pending: None,
            scratch,
        }
    }

    /// Set the base supplied by document retrieval.
    pub(super) fn set_base(&mut self, base: Iri<String>) -> Result<(), ReadError> {
        self.check_iri_size(base.as_str())?;
        self.prefixes.set_base(Some(base));
        self.store.table.invalidate();
        Ok(())
    }

    /// The bindings in force.
    pub(super) const fn prefixes(&self) -> &PrefixMap {
        &self.prefixes
    }

    pub(super) fn checkpoint(&mut self, window: &Window) -> Checkpoint {
        Checkpoint {
            anonymous_count: self.anonymous_count,
            statements: self.statements,
            prefixes: self.prefixes.clone(),
            graph: self.graph.clone(),
            next: self.next.clone(),
            frames: self.frames.clone(),
            store: self.store.checkpoint(),
            iris: self.iris.clone(),
            pending: self.pending,
            position: window.lexemes.position(),
        }
    }

    pub(super) fn restore(&mut self, checkpoint: Checkpoint, window: &mut Window) {
        self.anonymous_count = checkpoint.anonymous_count;
        self.statements = checkpoint.statements;
        self.prefixes = checkpoint.prefixes;
        self.graph = checkpoint.graph;
        self.next = checkpoint.next;
        self.frames = checkpoint.frames;
        self.store.restore(checkpoint.store);
        self.iris = checkpoint.iris;
        self.pending = checkpoint.pending;
        window.lexemes.rewind(checkpoint.position);
    }

    /// Keep a step that ran from a checkpoint.
    pub(super) fn commit(&mut self) {
        self.store.commit();
    }

    /// What a view of a held term needs besides the store.
    pub(super) fn view_context(&self) -> ViewContext<'_> {
        ViewContext {
            scope: &self.scope,
            vocabulary: &self.vocabulary,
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
