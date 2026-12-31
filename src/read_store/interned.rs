//! Recently read IRIs, kept by the token that spelled them.
//!
//! A document repeats its predicates, classes and datatypes. The table
//! keeps the IRI each recent IRI token resolved to, so a repeated token is
//! looked up instead of expanded and validated again, and its terms share
//! the entry instead of copying it. Entries are pinned while terms hold
//! them. A token enters the table only when it is seen a second time, so
//! the many tokens a document spells once never displace those it repeats;
//! it then takes an unpinned entry of its set that was not read again since
//! the last miss.

use iri_rfc3987::Iri;

use crate::{read::lexeme::Kind, text_eq::TextEq};

/// An entry of the [`IriTable`], pinned once per holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Interned(u32);

/// A table position that missed, to be filled, with the token's hash.
#[derive(Clone, Copy)]
pub(crate) struct Bucket {
    index: u32,
    hash: u32,
}

/// What an entry holds: an IRI, or the buffer of one.
#[derive(Clone)]
enum Content {
    Iri(Iri<String>),
    Spare(String),
}

#[derive(Clone)]
struct Entry {
    /// The token kind and text the IRI was read from.
    kind: Kind,
    key: String,
    content: Content,
    pins: u32,
    /// Read again since the last token that missed into its set.
    reused: bool,
    /// The prefix and base bindings the IRI was resolved with; 0 when the
    /// entry is empty.
    generation: u32,
}

impl Entry {
    #[inline]
    fn matches(&self, kind: Kind, key: &str, generation: u32) -> bool {
        self.generation == generation && self.kind == kind && self.key.text_eq(key)
    }

    /// Whether a missing token may take the entry, clearing its mark.
    fn yields(&mut self, generation: u32) -> bool {
        self.pins == 0 && (!std::mem::take(&mut self.reused) || self.generation != generation)
    }
}

/// The pins of an [`IriTable`] before a step that may be undone.
// bounded: one count per entry.
pub(super) struct Pins(Box<[u32]>);

/// A small set-associative table of recent IRI tokens and their IRIs.
pub(crate) struct IriTable {
    // bounded: `IriTable::SETS * IriTable::WAYS` entries, each within the
    // token limit. None before the first token that is seen twice.
    entries: Vec<Entry>,
    /// Hashes of tokens seen once, by their low bits.
    // bounded: `IriTable::SEEN` hashes.
    seen: Vec<u32>,
    generation: u32,
    /// No entry is replaced while a step may be undone, so that undoing it
    /// only has to restore the pins.
    frozen: bool,
}

impl IriTable {
    const SETS: usize = 16;
    const WAYS: usize = 2;
    const SEEN: usize = 64;
    /// The longest token and the longest IRI worth keeping: all of them
    /// together stay small, whatever short names stand for.
    pub(crate) const LONGEST: usize = 1024;

    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            seen: vec![0; Self::SEEN],
            generation: 1,
            frozen: false,
        }
    }

    /// Many small documents repeat no token, and need no entries.
    #[cold]
    fn empty() -> Vec<Entry> {
        let empty = Entry {
            kind: Kind::End,
            key: String::new(),
            content: Content::Spare(String::new()),
            pins: 0,
            reused: false,
            generation: 0,
        };
        vec![empty; Self::SETS * Self::WAYS]
    }

    /// Keep or release every entry's content; see [`IriTable::restore_pins`].
    pub(crate) fn freeze(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// How often each entry is pinned.
    pub(super) fn pins(&self) -> Pins {
        Pins(self.entries.iter().map(|entry| entry.pins).collect())
    }

    /// Return to the pins before an undone step.
    pub(super) fn restore_pins(&mut self, saved: &Pins) {
        for (entry, &pins) in self.entries.iter_mut().zip(&saved.0) {
            entry.pins = pins;
        }
    }

    /// Empty every entry for another document, keeping the buffers.
    pub(super) fn clear(&mut self) {
        for entry in &mut self.entries {
            entry.pins = 0;
            entry.reused = false;
            entry.generation = 0;
        }
        self.seen.fill(0);
        self.generation = 1;
        self.frozen = false;
    }

    /// Bytes the entries' buffers take.
    pub(super) fn text_capacity(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| {
                let content = match &entry.content {
                    Content::Iri(iri) => iri.as_str().len(),
                    Content::Spare(buffer) => buffer.capacity(),
                };
                entry.key.capacity() + content
            })
            .sum()
    }

    /// Forget every entry, after the prefixes or the base changed.
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1).max(1);
    }

    /// The entry of the token `kind` spelled `key`, pinned, or the set it
    /// would go to.
    #[inline]
    pub(crate) fn lookup(&mut self, kind: Kind, key: &str) -> Result<Interned, Bucket> {
        let hash = Self::hash(key);
        let set = hash as usize % Self::SETS * Self::WAYS;
        for index in set..set + Self::WAYS {
            if let Some(entry) = self.entries.get_mut(index)
                && entry.matches(kind, key, self.generation)
            {
                entry.pins += 1;
                entry.reused = true;
                return Ok(Interned(index as u32));
            }
        }
        Err(Bucket {
            index: set as u32,
            hash,
        })
    }

    /// An entry of the missed set and its emptied IRI buffer, when the
    /// token `key` was seen before and an entry may be taken.
    pub(crate) fn claim(&mut self, bucket: Bucket, key: &str) -> Option<(Bucket, String)> {
        if self.frozen || key.len() > Self::LONGEST {
            return None;
        }
        let seen = &mut self.seen[bucket.hash as usize % Self::SEEN];
        if std::mem::replace(seen, bucket.hash) != bucket.hash {
            return None;
        }
        if self.entries.is_empty() {
            self.entries = Self::empty();
        }
        let set = bucket.index as usize;
        let generation = self.generation;
        let index =
            (set..set + Self::WAYS).find(|&index| self.entries[index].yields(generation))?;
        let entry = &mut self.entries[index];
        entry.generation = 0;
        let content = std::mem::replace(&mut entry.content, Content::Spare(String::new()));
        let mut buffer = match content {
            Content::Iri(iri) => iri.into_string(),
            Content::Spare(buffer) => buffer,
        };
        buffer.clear();
        Some((
            Bucket {
                index: index as u32,
                hash: bucket.hash,
            },
            buffer,
        ))
    }

    /// Give back a claimed buffer that did not become an IRI.
    pub(crate) fn unclaim(&mut self, entry: Bucket, buffer: String) {
        self.entries[entry.index as usize].content = Content::Spare(buffer);
    }

    /// Fill a claimed entry with `iri`, read from `key`, pinned once.
    pub(crate) fn fill(
        &mut self,
        entry: Bucket,
        kind: Kind,
        key: &str,
        iri: Iri<String>,
    ) -> Interned {
        let index = entry.index;
        let entry = &mut self.entries[index as usize];
        entry.kind = kind;
        entry.key.clear();
        entry.key.push_str(key);
        entry.content = Content::Iri(iri);
        entry.pins = 1;
        entry.reused = false;
        entry.generation = self.generation;
        Interned(index)
    }

    #[inline]
    pub(crate) fn unpin(&mut self, interned: Interned) {
        self.entries[interned.0 as usize].pins -= 1;
    }

    #[inline]
    pub(crate) fn get(&self, interned: Interned) -> &Iri<String> {
        match &self.entries[interned.0 as usize].content {
            Content::Iri(iri) => iri,
            Content::Spare(_) => unreachable!("a pinned entry holds an IRI"),
        }
    }

    /// A hash of the token's length and its first and last eight bytes,
    /// in constant time. Tokens of one table differ mostly at their ends;
    /// tokens that collide only share a set, as the key is compared in
    /// full.
    #[inline(always)]
    fn hash(key: &str) -> u32 {
        const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
        let bytes = key.as_bytes();
        let (first, last) = match bytes.len() {
            0..8 => {
                let mut word = [0; 8];
                word[..bytes.len()].copy_from_slice(bytes);
                (u64::from_le_bytes(word), 0)
            }
            length => (
                u64::from_le_bytes(*bytes.first_chunk().expect("eight bytes")),
                u64::from_le_bytes(bytes[length - 8..].try_into().expect("eight bytes")),
            ),
        };
        let hash = (first ^ last.rotate_left(29) ^ bytes.len() as u64).wrapping_mul(SEED);
        // The high bits mix every input bit; fold them down.
        ((hash >> 32) ^ (hash >> 7)) as u32
    }
}
