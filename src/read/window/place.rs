//! Where the window's bytes stand in the document.

#[cfg(test)]
mod work;

use std::ops::Range;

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
    /// The line breaks before the front, not counting those in gaps. All
    /// other counts of line breaks go on from this one.
    passed: u64,
    /// How many line breaks there are before the end of each block of the
    /// window, as far as it is scanned. A block has [`Self::BLOCK`] bytes.
    // bounded: one number for each block of the window.
    blocks: Vec<u64>,
    /// How many bytes of the first of `blocks` have left the window.
    skew: usize,
    /// A byte that was counted up to, with its line breaks: the last comment,
    /// or where input was last dropped.
    mark: (usize, u64),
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
            passed: 0,
            blocks: Vec::new(),
            skew: 0,
            mark: (0, 0),
            gaps: Vec::new(),
            last: 0,
            wide: Vec::new(),
            at_front: false,
            taken: DocumentPosition::START,
            #[cfg(test)]
            work: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The line breaks in `bytes`.
    fn count(&self, bytes: &[u8]) -> u64 {
        #[cfg(test)]
        self.work
            .fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
        memchr::memchr_iter(b'\n', bytes).count() as u64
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
        if (scanned + self.skew) / Self::BLOCK > self.blocks.len() {
            self.count_blocks(window, scanned);
        }
    }

    #[cold]
    fn count_blocks(&mut self, window: &[u8], scanned: usize) {
        for block in self.blocks.len()..(scanned + self.skew) / Self::BLOCK {
            let end = (block + 1) * Self::BLOCK - self.skew;
            self.blocks.push(self.lines_before(window, end));
        }
    }

    /// The line breaks before the window's byte `at`, counted from the last
    /// byte before it for which they are known.
    fn lines_before(&self, window: &[u8], at: usize) -> u64 {
        let blocks = self.blocks.len().min((at + self.skew) / Self::BLOCK);
        let mut known = match blocks.checked_sub(1) {
            Some(last) => (blocks * Self::BLOCK - self.skew, self.blocks[last]),
            None => (0, self.passed),
        };
        if (known.0..=at).contains(&self.mark.0) {
            known = self.mark;
        }
        known.1 + self.count(&window[known.0..at])
    }

    /// The place of the comment at the window's byte `at`. Comments come in
    /// the order of the document, so each is counted from the one before it.
    #[cfg(feature = "document-writer")]
    pub(super) fn of_comment(&mut self, window: &[u8], at: usize) -> DocumentPosition {
        self.mark = (at, self.lines_before(window, at));
        self.of_line(at, self.mark.1)
    }

    /// The place of the window's byte `at`.
    pub(super) fn of(&self, window: &[u8], at: usize) -> DocumentPosition {
        self.of_line(at, self.lines_before(window, at))
    }

    /// The place of the window's byte `at`, with `lines` line breaks before
    /// it.
    fn of_line(&self, at: usize, lines: u64) -> DocumentPosition {
        self.with_gaps(
            Self::advance(self.front, at as u64, lines - self.passed),
            at,
        )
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
        let lines = self.lines_before(window, count);
        self.front = self.of_line(count, lines);
        self.move_counted(count, lines);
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

    /// What is counted moves along when the first `count` bytes, with the
    /// line breaks up to `lines`, are dropped: what stays in the window is not
    /// counted again.
    fn move_counted(&mut self, count: usize, lines: u64) {
        self.passed = lines;
        self.mark = match self.mark.0.checked_sub(count) {
            Some(at) => (at, self.mark.1),
            None => (0, lines),
        };
        let gone = (count + self.skew) / Self::BLOCK;
        if gone < self.blocks.len() {
            self.blocks.drain(..gone);
            self.skew = (count + self.skew) % Self::BLOCK;
        } else {
            self.blocks.clear();
            self.skew = 0;
        }
    }

    /// The bytes `dropped` of `window` are being dropped from before its byte
    /// `before`, behind which there is no gap. Those up to `before` stay where
    /// they are, and so does what is counted of them.
    pub(super) fn drop_between(&mut self, window: &[u8], dropped: Range<usize>, before: usize) {
        if dropped.is_empty() {
            return;
        }
        if self.mark.0 != before {
            self.mark = (before, self.lines_before(window, before));
        }
        self.blocks.truncate((before + self.skew) / Self::BLOCK);
        let dropped = &window[dropped];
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
