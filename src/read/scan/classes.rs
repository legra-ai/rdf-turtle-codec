//! Byte-class tables: the scanner dispatches on a token's first byte and
//! runs over ASCII names through table lookups instead of chains of
//! comparisons.

/// What a byte can start.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    Angle,
    Quote,
    At,
    Number,
    Dot,
    Underscore,
    Symbol,
    /// A name, a bare word, or a byte the name rules reject.
    Name,
}

/// What a byte is inside an ASCII name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NameByte {
    /// A letter.
    Letter,
    /// A digit, `_` or `-`.
    Inner,
    Dot,
    Colon,
    /// A byte that ends a name and may follow one.
    End,
    /// Anything the fast path leaves to the full name grammar: escapes,
    /// `%`, non-ASCII, and bytes that may not follow a name.
    Other,
}

impl Start {
    const TABLE: [Self; 256] = Self::table();

    #[inline(always)]
    pub(super) fn of(byte: u8) -> Self {
        Self::TABLE[usize::from(byte)]
    }

    const fn table() -> [Self; 256] {
        let mut table = [Self::Name; 256];
        table[b'<' as usize] = Self::Angle;
        table[b'"' as usize] = Self::Quote;
        table[b'\'' as usize] = Self::Quote;
        table[b'@' as usize] = Self::At;
        let mut digit = b'0';
        while digit <= b'9' {
            table[digit as usize] = Self::Number;
            digit += 1;
        }
        table[b'+' as usize] = Self::Number;
        table[b'-' as usize] = Self::Number;
        table[b'.' as usize] = Self::Dot;
        table[b'_' as usize] = Self::Underscore;
        let symbols = b"^{},;()[]~>|";
        let mut index = 0;
        while index < symbols.len() {
            table[symbols[index] as usize] = Self::Symbol;
            index += 1;
        }
        table
    }
}

impl NameByte {
    const TABLE: [Self; 256] = Self::table();

    #[inline(always)]
    pub(super) fn of(byte: u8) -> Self {
        Self::TABLE[usize::from(byte)]
    }

    const fn table() -> [Self; 256] {
        let mut table = [Self::Other; 256];
        let mut byte = 0u8;
        while byte < 0x80 {
            table[byte as usize] = if byte.is_ascii_alphabetic() {
                Self::Letter
            } else if byte.is_ascii_digit() || byte == b'_' || byte == b'-' {
                Self::Inner
            } else {
                Self::Other
            };
            byte += 1;
        }
        table[b'.' as usize] = Self::Dot;
        table[b':' as usize] = Self::Colon;
        // Exactly the bytes, besides `.`, that end a name and may follow it.
        let ends = b" \t\n\r#{},;<>^\"'()[]|~";
        let mut index = 0;
        while index < ends.len() {
            table[ends[index] as usize] = Self::End;
            index += 1;
        }
        table
    }

    /// Whether the byte may continue a name: a letter, digit, `_` or `-`.
    #[inline(always)]
    pub(super) fn is_name(self) -> bool {
        matches!(self, Self::Letter | Self::Inner)
    }
}
