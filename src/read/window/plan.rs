//! The size of the input window within the caller's memory budget.

use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};

/// How large the window is, apart from tokens that need more.
///
/// It starts at 2 KiB, or at the hinted length, and doubles up to the
/// budget while reads fill it.
pub(super) struct WindowPlan {
    /// The size at the next refill.
    size: usize,
    /// The size up to which reads that fill the window double it.
    max: usize,
    hint: Option<LengthHint>,
    /// The room offered when the read now under way began. A source such
    /// as `tokio::fs::File` reads no more than that, however much room the
    /// parser frees before the bytes arrive.
    offered: Option<usize>,
}

impl WindowPlan {
    /// The window for a source of unknown length.
    pub(super) const DEFAULT: MemoryBudget = MemoryBudget::new(2048);
    pub(super) const MINIMUM: MemoryBudget = MemoryBudget::new(512);
    /// Tokens are located by 32-bit offsets, so a larger budget buys no
    /// larger window.
    const LARGEST: usize = 1 << 30;

    pub(super) const fn new() -> Self {
        Self {
            size: Self::DEFAULT.bytes(),
            max: Self::DEFAULT.bytes(),
            hint: None,
            offered: None,
        }
    }

    pub(super) fn set_budget(&mut self, budget: MemoryBudget) -> Result<(), MemoryBudgetError> {
        self.max = budget.at_least(Self::MINIMUM)?.bytes().min(Self::LARGEST);
        self.restart();
        Ok(())
    }

    pub(super) fn set_hint(&mut self, hint: LengthHint) {
        self.hint = Some(hint);
        self.restart();
    }

    fn restart(&mut self) {
        let first = self.hint.map_or(Self::DEFAULT.bytes(), |hint| {
            hint.input_buffer(self.max).max(Self::MINIMUM.bytes())
        });
        self.size = first.min(self.max);
    }

    pub(super) const fn size(&self) -> usize {
        self.size
    }

    pub(super) const fn max(&self) -> usize {
        self.max
    }

    /// The source has nothing yet for the `room` it was offered.
    pub(super) fn offered(&mut self, room: usize) {
        self.offered.get_or_insert(room);
    }

    /// A read brought `read` bytes; `room` was free when it ended. If it
    /// used all it was offered, and that was at least half the window, the
    /// source may have had more to give.
    pub(super) fn received(&mut self, read: usize, room: usize) {
        let offered = self.offered.take().unwrap_or(room);
        if read >= offered && 2 * offered >= self.size {
            self.size = (2 * self.size).min(self.max);
        }
    }
}
