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

    /// A filled slot that `matches` accepts, marked as referenced. The
    /// `hint` slot (where the caller found its last match) is tried first
    /// and then updated.
    #[inline(always)]
    pub(super) fn find(&mut self, hint: &mut usize, matches: impl Fn(&T) -> bool) -> Option<usize> {
        let accepts = |slot: usize| self.slots[slot].as_ref().is_some_and(&matches);
        let slot = if accepts(*hint) {
            *hint
        } else {
            (0..N).find(|&slot| accepts(slot))?
        };
        self.referenced[slot] = true;
        *hint = slot;
        Some(slot)
    }

    /// Mark `slot` as referenced after a hit found through [`Self::peek`].
    #[inline(always)]
    pub(super) fn touch(&mut self, slot: usize) {
        self.referenced[slot] = true;
    }

    /// The entry in `slot`, if filled, without marking it referenced.
    #[inline(always)]
    pub(super) fn peek(&self, slot: usize) -> Option<&T> {
        self.slots[slot].as_ref()
    }

    #[inline(always)]
    pub(super) fn get(&self, slot: usize) -> &T {
        self.slots[slot].as_ref().expect("found slots are filled")
    }

    /// Empty the slots whose entries `matches` accepts.
    pub(super) fn forget(&mut self, matches: impl Fn(&T) -> bool) {
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(&matches) {
                *slot = None;
            }
        }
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
