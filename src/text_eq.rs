//! Equality of the short texts a writer compares per statement, inlined.
//!
//! `==` on strings calls the C library's `memcmp`, whose per-call cost
//! dominates the comparison of the few dozen bytes of an IRI or label on
//! some processors. These comparisons run inline, eight bytes at a time.

/// Inline equality and prefix tests on text.
pub(crate) trait TextEq {
    /// Whether `self` and `other` hold the same bytes.
    fn text_eq(&self, other: &str) -> bool;

    /// Whether `self` begins with `prefix`.
    fn text_starts_with(&self, prefix: &str) -> bool;
}

impl TextEq for str {
    #[inline(always)]
    fn text_eq(&self, other: &str) -> bool {
        self.len() == other.len() && Words::same(self.as_bytes(), other.as_bytes())
    }

    #[inline(always)]
    fn text_starts_with(&self, prefix: &str) -> bool {
        self.len() >= prefix.len()
            && Words::same(&self.as_bytes()[..prefix.len()], prefix.as_bytes())
    }
}

/// Byte slices of equal length read as machine words.
struct Words;

impl Words {
    const WIDTH: usize = 8;

    /// Compare two slices of equal length: whole words from the end, where
    /// IRIs of one namespace differ, then the leading partial word.
    #[inline(always)]
    fn same(left: &[u8], right: &[u8]) -> bool {
        debug_assert_eq!(left.len(), right.len());
        let length = left.len();
        if length < Self::WIDTH {
            return left.iter().zip(right).all(|(a, b)| a == b);
        }
        let mut end = length;
        while end >= Self::WIDTH {
            if Self::word(left, end - Self::WIDTH) != Self::word(right, end - Self::WIDTH) {
                return false;
            }
            end -= Self::WIDTH;
        }
        // The first `end` bytes remain: compare the overlapping first word.
        end == 0 || Self::word(left, 0) == Self::word(right, 0)
    }

    #[inline(always)]
    fn word(bytes: &[u8], at: usize) -> u64 {
        let mut word = [0; Self::WIDTH];
        word.copy_from_slice(&bytes[at..at + Self::WIDTH]);
        u64::from_ne_bytes(word)
    }
}

#[cfg(test)]
mod tests {
    use super::TextEq;

    #[test]
    fn compares_every_length_and_position() {
        let base = "http://example.org/resource/g12345678";
        for length in 0..=base.len() {
            let text = &base[..length];
            assert!(text.text_eq(text));
            assert!(base.text_starts_with(text));
            for at in 0..length {
                let mut changed = text.as_bytes().to_vec();
                changed[at] ^= 1;
                let changed = std::str::from_utf8(&changed).unwrap();
                assert!(!text.text_eq(changed));
                assert!(!base.text_starts_with(changed));
            }
        }
        assert!(!"ab".text_eq("abc"));
        assert!(!"ab".text_starts_with("abc"));
    }
}
