//! Recently read IRIs, kept by the token that spelled them.
//!
//! A document repeats its predicates, classes and datatypes. The table
//! keeps the IRI each recent IRI token resolved to, so a repeated token is
//! looked up instead of expanded and validated again, and its terms share
//! the entry instead of copying it. Entries are pinned while terms hold
//! them; an unpinned entry is reused for the next token that hashes to it.

use iri_rfc3987::Iri;

use crate::read::lexeme::Kind;

/// An entry of the [`IriTable`], pinned once per holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Interned(u32);

/// A table position that missed, to be filled.
#[derive(Clone, Copy)]
pub(crate) struct Bucket(u32);

#[derive(Clone)]
struct Entry {
    /// The token kind and text the IRI was read from.
    kind: Kind,
    key: String,
    iri: Option<Iri<String>>,
    /// The IRI buffer while no IRI is held.
    spare: String,
    pins: u32,
    /// The prefix and base bindings the IRI was resolved with.
    generation: u32,
}

/// A direct-mapped table of recent IRI tokens and their IRIs.
pub(crate) struct IriTable {
    // bounded: `IriTable::ENTRIES` entries, each within the token limit.
    entries: Vec<Entry>,
    generation: u32,
    /// No entry is replaced while a step may be undone, so that undoing it
    /// only has to recount the pins.
    frozen: bool,
}

impl IriTable {
    const ENTRIES: usize = 256;

    pub(crate) fn new() -> Self {
        let empty = Entry {
            kind: Kind::End,
            key: String::new(),
            iri: None,
            spare: String::new(),
            pins: 0,
            generation: 0,
        };
        Self {
            entries: vec![empty; Self::ENTRIES],
            generation: 1,
            frozen: false,
        }
    }

    /// Keep or release every entry's content; see [`IriTable::recount`].
    pub(crate) fn freeze(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// Pin each entry once per holder in `holders`, after an undone step.
    pub(crate) fn recount(&mut self, holders: impl Iterator<Item = Interned>) {
        for entry in &mut self.entries {
            entry.pins = 0;
        }
        for interned in holders {
            self.entries[interned.0 as usize].pins += 1;
        }
    }

    /// Forget every entry, after the prefixes or the base changed.
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1).max(1);
    }

    /// The entry of the token `kind` spelled `key`, pinned, or the bucket
    /// it would take.
    pub(crate) fn lookup(&mut self, kind: Kind, key: &str) -> Result<Interned, Bucket> {
        let index = Self::bucket_of(key);
        let entry = &mut self.entries[index];
        if entry.generation == self.generation && entry.kind == kind && entry.key == key {
            entry.pins += 1;
            return Ok(Interned(index as u32));
        }
        Err(Bucket(index as u32))
    }

    /// The emptied IRI buffer of `bucket` when no term holds its entry.
    pub(crate) fn claim(&mut self, bucket: Bucket) -> Option<String> {
        let entry = &mut self.entries[bucket.0 as usize];
        if entry.pins > 0 || self.frozen {
            return None;
        }
        entry.generation = 0;
        let mut buffer = match entry.iri.take() {
            Some(iri) => iri.into_string(),
            None => std::mem::take(&mut entry.spare),
        };
        buffer.clear();
        Some(buffer)
    }

    /// Give back a claimed buffer that did not become an IRI.
    pub(crate) fn unclaim(&mut self, bucket: Bucket, buffer: String) {
        self.entries[bucket.0 as usize].spare = buffer;
    }

    /// Fill a claimed `bucket` with `iri`, read from `key`, pinned once.
    pub(crate) fn fill(
        &mut self,
        bucket: Bucket,
        kind: Kind,
        key: &str,
        iri: Iri<String>,
    ) -> Interned {
        let entry = &mut self.entries[bucket.0 as usize];
        entry.kind = kind;
        entry.key.clear();
        entry.key.push_str(key);
        entry.iri = Some(iri);
        entry.pins = 1;
        entry.generation = self.generation;
        Interned(bucket.0)
    }

    pub(crate) fn unpin(&mut self, interned: Interned) {
        self.entries[interned.0 as usize].pins -= 1;
    }

    pub(crate) fn get(&self, interned: Interned) -> &Iri<String> {
        self.entries[interned.0 as usize]
            .iri
            .as_ref()
            .expect("a pinned entry holds an IRI")
    }

    /// FNV-1a over the token text.
    fn bucket_of(key: &str) -> usize {
        let mut hash: u32 = 0x811c_9dc5;
        for &byte in key.as_bytes() {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        (hash ^ (hash >> 16)) as usize % Self::ENTRIES
    }
}
