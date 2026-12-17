//! A tiny fixed-capacity cache with second-chance (CLOCK) replacement, so a
//! stream of one-off misses does not evict entries that keep hitting.

/// Up to `N` entries, each with a referenced bit set on every hit.
pub(super) struct Clock<T, const N: usize> {
    slots: [Option<T>; N],
    referenced: [bool; N],
    hand: usize,
    last: usize,
}

impl<T, const N: usize> Clock<T, N> {
    pub(super) const fn new() -> Self {
        Self {
            slots: [const { None }; N],
            referenced: [false; N],
            hand: 0,
            last: 0,
        }
    }

    /// A filled slot that `matches` accepts, marked as referenced. The
    /// slot that matched last time is tried first.
    pub(super) fn find(&mut self, matches: impl Fn(&T) -> bool) -> Option<usize> {
        let accepts = |slot: usize| self.slots[slot].as_ref().is_some_and(&matches);
        let slot = if accepts(self.last) {
            self.last
        } else {
            (0..N).find(|&slot| accepts(slot))?
        };
        self.referenced[slot] = true;
        self.last = slot;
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
