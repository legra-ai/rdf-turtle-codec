//! Where the window's bytes stand in the document.

use rdf_structural_model::DocumentPosition;

use super::Window;
use crate::read::lexeme::{Kind, Lexeme};

/// The document position of every byte in the window.
///
/// Input leaves the window in runs, and only then are its line breaks
/// counted, so reading keeps no position per token.
pub(super) struct Places {
    /// The place of the window's first byte.
    front: DocumentPosition,
    // bounded: one gap per untaken token and one before the unscanned
    // bytes, and another for each 4 GiB of whitespace or comment.
    gaps: Vec<Gap>,
    /// The step failed at the front token, not at the last one taken.
    at_front: bool,
}

/// Input that was dropped from between two bytes of the window.
#[derive(Clone, Copy)]
struct Gap {
    /// The window's byte that follows the dropped input.
    before: u32,
    bytes: u32,
    lines: u32,
}

impl Places {
    pub(super) const fn new() -> Self {
        Self {
            front: DocumentPosition::START,
            gaps: Vec::new(),
            at_front: false,
        }
    }

    /// The place after `bytes`, which start at the place `from`.
    fn after(from: DocumentPosition, bytes: &[u8]) -> DocumentPosition {
        let lines = memchr::memchr_iter(b'\n', bytes).count() as u64;
        Self::advance(from, bytes.len() as u64, lines)
    }

    fn advance(from: DocumentPosition, bytes: u64, lines: u64) -> DocumentPosition {
        DocumentPosition::new(
            from.byte_offset().saturating_add(bytes),
            from.line().saturating_add(lines),
        )
    }

    /// The place of the window's byte `at`.
    fn of(&self, window: &[u8], at: usize) -> DocumentPosition {
        self.gaps
            .iter()
            .take_while(|gap| gap.before as usize <= at)
            .fold(Self::after(self.front, &window[..at]), |place, gap| {
                Self::advance(place, u64::from(gap.bytes), u64::from(gap.lines))
            })
    }

    /// The first `count` bytes of `window` are about to be dropped.
    pub(super) fn drop_front(&mut self, window: &[u8], count: usize) {
        self.front = self.of(window, count);
        if self.gaps.is_empty() {
            return;
        }
        self.gaps.retain_mut(|gap| {
            let keep = gap.before as usize > count;
            if keep {
                gap.before -= Self::small(count);
            }
            keep
        });
    }

    fn small(count: usize) -> u32 {
        u32::try_from(count).expect("the input window is bounded")
    }
}

/// Collects the gaps of a window being packed.
pub(super) struct Packing {
    // bounded: as `Places::gaps`, which it becomes.
    gaps: Vec<Gap>,
    /// How many of `Places::gaps` moved here.
    moved: usize,
}

impl Packing {
    pub(super) fn new(tokens: usize) -> Self {
        Self {
            gaps: Vec::with_capacity(tokens + 1),
            moved: 0,
        }
    }

    /// Drop `dropped`, which ends at the window's byte `old`; that byte
    /// moves to `new`.
    pub(super) fn drop_between(&mut self, places: &Places, dropped: &[u8], old: usize, new: usize) {
        let before = Places::small(new);
        while let Some(gap) = places.gaps.get(self.moved)
            && gap.before as usize <= old
        {
            self.push(Gap { before, ..*gap });
            self.moved += 1;
        }
        if !dropped.is_empty() {
            self.push(Gap {
                before,
                bytes: Places::small(dropped.len()),
                lines: Places::small(memchr::memchr_iter(b'\n', dropped).count()),
            });
        }
    }

    /// Add `gap`, joined with the last one where both are at one place.
    fn push(&mut self, gap: Gap) {
        if let Some(last) = self.gaps.last_mut()
            && last.before == gap.before
            && let Some(bytes) = last.bytes.checked_add(gap.bytes)
        {
            last.bytes = bytes;
            // Fewer than the bytes, so this fits too.
            last.lines += gap.lines;
        } else {
            self.gaps.push(gap);
        }
    }

    pub(super) fn finish(self, places: &mut Places) {
        places.gaps = self.gaps;
    }
}

impl Lexeme {
    /// Bytes of an opening delimiter before the token's text.
    fn opening(&self) -> u64 {
        match self.kind {
            Kind::Iri => 1,
            Kind::Blank => 2,
            // A long string is marked 1.
            Kind::String => 1 + 2 * self.mark() as u64,
            _ => 0,
        }
    }
}

impl Window {
    /// The parser's error is about the front token, which it did not take.
    #[cold]
    pub(crate) fn fail_at_front(&mut self) {
        self.places.at_front = true;
    }

    /// Where the step that just failed stood: the start of the last token
    /// it took, or of the front token if that is what it failed at.
    pub(crate) fn failed_at(&self) -> DocumentPosition {
        let last = (!self.places.at_front)
            .then(|| self.lexemes.last_taken())
            .flatten();
        match last.or(self.lexemes.get(0)) {
            Some(lexeme) => {
                let text = self.places.of(&self.bytes, lexeme.start());
                DocumentPosition::new(
                    text.byte_offset().saturating_sub(lexeme.opening()),
                    text.line(),
                )
            }
            None => self.places.of(&self.bytes, self.scanned),
        }
    }
}
