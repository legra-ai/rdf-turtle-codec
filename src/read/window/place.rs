//! Where the window's bytes stand in the document.

#[cfg(test)]
mod work;

use rdf_structural_model::DocumentPosition;

use super::Window;
use crate::read::lexeme::{Kind, Lexeme};

/// The document position of every byte in the window.
///
/// Input leaves the window in runs, and only then are its line breaks
/// counted, so reading keeps no position per token. In a long window, which
/// only a long token or a large budget makes, they are also counted per
/// block as it is scanned, so that a place in it costs no more than in a
/// short one.
pub(super) struct Places {
    /// The place of the window's first byte.
    front: DocumentPosition,
    /// How many line breaks the window has before the end of each of its
    /// whole blocks, as far as it is scanned.
    // bounded: one number for each [`Self::BLOCK`] bytes of the window.
    blocks: Vec<u64>,
    /// The byte of the last comment and its place without the gaps, from
    /// which the next comment is counted.
    comment: (usize, DocumentPosition),
    // bounded: one gap per untaken token and one before the unscanned
    // bytes, together with `wide`.
    gaps: Vec<Gap>,
    /// The window's byte that follows the last of `gaps`.
    last: usize,
    // bounded: as `gaps`.
    wide: Vec<WideGap>,
    /// The step failed at the front token, not at the last one taken.
    at_front: bool,
    /// The place of the last token that was taken before the window moved.
    taken: DocumentPosition,
    /// The bytes looked at for places so far.
    #[cfg(test)]
    work: std::sync::atomic::AtomicU64,
}

/// Input that was dropped from between two bytes of the window. Most gaps
/// are a delimiter and a space, so there is a small form for these.
#[derive(Clone, Copy)]
struct Gap {
    /// From the byte after the previous gap to the one after this gap.
    step: u16,
    bytes: u8,
    lines: u8,
}

/// A gap that does not fit in a [`Gap`], such as a long comment.
struct WideGap {
    /// The window's byte that follows the dropped input.
    before: usize,
    bytes: u64,
    lines: u64,
}

impl Places {
    /// The most bytes that are counted again for a place.
    const BLOCK: usize = 4096;

    pub(super) const fn new() -> Self {
        Self {
            front: DocumentPosition::START,
            blocks: Vec::new(),
            comment: (0, DocumentPosition::START),
            gaps: Vec::new(),
            last: 0,
            wide: Vec::new(),
            at_front: false,
            taken: DocumentPosition::START,
            #[cfg(test)]
            work: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The place after `bytes`, which start at the place `from`.
    fn after(&self, from: DocumentPosition, bytes: &[u8]) -> DocumentPosition {
        #[cfg(test)]
        self.work
            .fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
        let lines = memchr::memchr_iter(b'\n', bytes).count() as u64;
        Self::advance(from, bytes.len() as u64, lines)
    }

    fn advance(from: DocumentPosition, bytes: u64, lines: u64) -> DocumentPosition {
        DocumentPosition::new(
            from.byte_offset().saturating_add(bytes),
            from.line().saturating_add(lines),
        )
    }

    /// The first `scanned` bytes of `window` are scanned.
    #[inline]
    pub(super) fn scanned(&mut self, window: &[u8], scanned: usize) {
        if scanned / Self::BLOCK > self.blocks.len() {
            self.count_blocks(&window[..scanned]);
        }
    }

    #[cold]
    fn count_blocks(&mut self, scanned: &[u8]) {
        let counted = self.blocks.len();
        let (blocks, _) = scanned.as_chunks::<{ Self::BLOCK }>();
        for block in &blocks[counted..] {
            let before = self.blocks.last().copied().unwrap_or_default();
            let lines = self.after(DocumentPosition::START, block).line().get() - 1;
            self.blocks.push(before + lines);
        }
    }

    /// The place of the window's byte `at` if there were no gaps.
    fn without_gaps(&self, window: &[u8], at: usize) -> DocumentPosition {
        let blocks = self.blocks.len().min(at / Self::BLOCK);
        let lines = blocks.checked_sub(1).map_or(0, |last| self.blocks[last]);
        let counted = blocks * Self::BLOCK;
        let from = Self::advance(self.front, counted as u64, lines);
        self.after(from, &window[counted..at])
    }

    /// The window's bytes are about to move.
    fn forget_counted(&mut self) {
        self.blocks.clear();
        self.comment = (0, self.front);
    }

    /// The place of the comment at the window's byte `at`. Comments are asked
    /// for in the order of the document, so the bytes before them are counted
    /// once for all of them.
    #[cfg(feature = "document-writer")]
    pub(super) fn of_comment(&mut self, window: &[u8], at: usize) -> DocumentPosition {
        let (from, place) = self.comment;
        let place = self.after(place, &window[from..at]);
        self.comment = (at, place);
        self.with_gaps(place, at)
    }

    /// The place of the window's byte `at`.
    pub(super) fn of(&self, window: &[u8], at: usize) -> DocumentPosition {
        self.with_gaps(self.without_gaps(window, at), at)
    }

    /// Add what was dropped before the window's byte `at` to its `place`.
    fn with_gaps(&self, mut place: DocumentPosition, at: usize) -> DocumentPosition {
        let mut before = 0;
        for gap in &self.gaps {
            before += usize::from(gap.step);
            if before > at {
                break;
            }
            place = Self::advance(place, u64::from(gap.bytes), u64::from(gap.lines));
        }
        self.wide
            .iter()
            .take_while(|gap| gap.before <= at)
            .fold(place, |place, gap| {
                Self::advance(place, gap.bytes, gap.lines)
            })
    }

    /// The first `count` bytes of `window` are about to be dropped.
    pub(super) fn drop_front(&mut self, window: &[u8], count: usize) {
        self.front = self.of(window, count);
        self.forget_counted();
        let (mut passed, mut before) = (0, 0);
        for gap in &mut self.gaps {
            before += usize::from(gap.step);
            if before > count {
                // Steps are at most what they were: `count` lies between
                // the previous gap and this one.
                gap.step = u16::try_from(before - count).unwrap_or(gap.step);
                break;
            }
            passed += 1;
        }
        self.gaps.drain(..passed);
        self.last = self.last.saturating_sub(count);
        self.wide.retain_mut(|gap| {
            let keep = gap.before > count;
            if keep {
                gap.before -= count;
            }
            keep
        });
    }

    /// `dropped` is being dropped from before the window's byte `before`,
    /// behind which there is no gap.
    pub(super) fn drop_between(&mut self, dropped: &[u8], before: usize) {
        if dropped.is_empty() {
            return;
        }
        self.forget_counted();
        let mut bytes = dropped.len() as u64;
        let mut lines = dropped.iter().filter(|&&byte| byte == b'\n').count() as u64;
        if let Some(gap) = self.wide.last_mut()
            && gap.before == before
        {
            gap.bytes += bytes;
            gap.lines += lines;
            return;
        }
        if self.last == before
            && let Some(gap) = self.gaps.pop()
        {
            self.last -= usize::from(gap.step);
            bytes += u64::from(gap.bytes);
            lines += u64::from(gap.lines);
        }
        if let (Ok(step), Ok(small), Ok(few)) = (
            u16::try_from(before - self.last),
            u8::try_from(bytes),
            u8::try_from(lines),
        ) {
            self.gaps.push(Gap {
                step,
                bytes: small,
                lines: few,
            });
            self.last = before;
        } else {
            self.wide.push(WideGap {
                before,
                bytes,
                lines,
            });
        }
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
        match self.taken_at_failure().or(self.lexemes.get(0)) {
            Some(lexeme) => self.place_of(lexeme),
            None => self.places.of(&self.bytes, self.scanned),
        }
    }

    fn taken_at_failure(&self) -> Option<&Lexeme> {
        (!self.places.at_front)
            .then(|| self.lexemes.last_taken())
            .flatten()
    }

    /// Where the last token of the item just parsed starts, or the end of
    /// the input once there are no more items.
    pub(crate) fn item_place(&self) -> DocumentPosition {
        let lexeme = if self.places.at_front {
            self.lexemes.get(0)
        } else {
            self.lexemes.last_of_item()
        };
        lexeme.map_or(self.places.taken, |lexeme| self.place_of(lexeme))
    }

    /// The taken tokens are about to lose their text, but the next item may
    /// take none of its own, such as the `rdf:rest` of a collection.
    pub(super) fn keep_item_place(&mut self) {
        self.places.taken = self.item_place();
    }

    /// Where `lexeme`, which still locates its text, starts.
    fn place_of(&self, lexeme: &Lexeme) -> DocumentPosition {
        let text = self.places.of(&self.bytes, lexeme.start());
        DocumentPosition::new(
            text.byte_offset().saturating_sub(lexeme.opening()),
            text.line(),
        )
    }
}
