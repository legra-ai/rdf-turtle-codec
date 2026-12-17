//! A tiny fixed-capacity cache with second-chance (CLOCK) replacement, so a
//! stream of one-off misses does not evict entries that keep hitting.

/// Up to `N` entries, each with a referenced bit set on every hit.
pub(super) struct Clock<T, const N: usize> {
    slots: [Option<T>; N],
    referenced: [bool; N],
    hand: usize,
}

impl<T, const N: usize> Clock<T, N> {
    pub(super) const fn new() -> Self {
        Self {
            slots: [const { None }; N],
            referenced: [false; N],
            hand: 0,
        }
    }

    /// The first filled slot that `matches` accepts, marked as referenced.
    pub(super) fn find(&mut self, matches: impl Fn(&T) -> bool) -> Option<usize> {
        let slot = self
            .slots
            .iter()
            .position(|entry| entry.as_ref().is_some_and(&matches))?;
        self.referenced[slot] = true;
        Some(slot)
    }

    pub(super) fn get(&self, slot: usize) -> &T {
        self.slots[slot].as_ref().expect("found slots are filled")
    }

    /// The slot to overwrite: the first one from the hand that was not
    /// referenced since the hand last passed it.
    pub(super) fn victim(&mut self) -> &mut Option<T> {
        while self.referenced[self.hand] {
            self.referenced[self.hand] = false;
            self.hand = (self.hand + 1) % N;
        }
        let slot = self.hand;
        self.hand = (self.hand + 1) % N;
        &mut self.slots[slot]
    }
}
