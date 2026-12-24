//! The tokens scanned ahead of the parser.

use crate::read::{
    core::NestingLimits,
    lexeme::{Kind, Lexeme},
};

/// Scanned tokens the parser has not taken yet, oldest first.
pub(crate) struct Lexemes {
    // bounded: at most `Lexemes::CAPACITY` tokens.
    items: Vec<Lexeme>,
    head: usize,
    /// Taken tokens before this index no longer locate their text.
    lost: usize,
    /// `<<(` tokens among the untaken ones.
    opens: usize,
}

/// A whole step has to fit the queue.
const _: () = assert!(Lexemes::CAPACITY >= Lexemes::STEP + Lexemes::TRIPLE_TERM);

impl Lexemes {
    /// Tokens scanned ahead at most.
    pub(crate) const CAPACITY: usize = 320;
    /// Tokens the parser may take in one step outside triple terms. A step
    /// with this many tokens ahead cannot run out of them.
    const STEP: usize = 64;
    /// Tokens one triple term takes at most: six per nesting level, and two
    /// levels to spare for the one that exceeds the limit.
    const TRIPLE_TERM: usize = 6 * (NestingLimits::TRIPLES + 2);

    /// An empty queue in the allocation of `items`.
    pub(super) fn new(mut items: Vec<Lexeme>) -> Self {
        items.clear();
        items.reserve_exact(Self::CAPACITY);
        Self {
            items,
            head: 0,
            lost: 0,
            opens: 0,
        }
    }

    /// The queue's allocation.
    pub(super) fn into_items(self) -> Vec<Lexeme> {
        self.items
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.items.len() - self.head
    }

    #[inline]
    pub(crate) fn is_full(&self) -> bool {
        self.len() == Self::CAPACITY
    }

    /// Queue a scanned token. Tokens are only scanned between parsing
    /// steps, so a step's saved [`LexemePosition`] stays valid.
    #[inline]
    pub(crate) fn push(&mut self, lexeme: Lexeme) {
        if self.head == self.items.len() {
            self.items.clear();
            self.head = 0;
            self.lost = 0;
        } else if self.items.len() == Self::CAPACITY {
            self.items.drain(..self.head);
            self.head = 0;
            self.lost = 0;
        }
        self.opens += usize::from(lexeme.kind == Kind::TripleOpen);
        self.items.push(lexeme);
    }

    /// The untaken token `ahead` places from the front.
    #[inline]
    pub(crate) fn get(&self, ahead: usize) -> Option<&Lexeme> {
        self.items.get(self.head + ahead)
    }

    /// The window is about to move its bytes, which moves only the untaken
    /// tokens along.
    #[inline]
    pub(super) fn lose_taken(&mut self) {
        self.lost = self.head;
    }

    /// The last token taken, while it still locates its text.
    pub(super) fn last_taken(&self) -> Option<&Lexeme> {
        self.items.get(self.lost..self.head)?.last()
    }

    /// Take the front token.
    #[inline]
    pub(crate) fn advance(&mut self) {
        self.opens -= usize::from(self.items[self.head].kind == Kind::TripleOpen);
        self.head += 1;
    }

    /// Take the two brackets of an anonymous blank node.
    #[inline]
    pub(crate) fn advance_pair(&mut self) {
        self.head += 2;
    }

    /// Where the parser stands, to return to if a step runs out of tokens.
    pub(crate) fn position(&self) -> LexemePosition {
        LexemePosition {
            taken: self.head,
            opens: self.opens,
            len: self.items.len(),
        }
    }

    /// Return to `position`, giving back the tokens taken since. Tokens
    /// scanned since then stay.
    pub(crate) fn rewind(&mut self, position: LexemePosition) {
        self.head = position.taken;
        self.opens = position.opens;
        let extra = &self.items[position.len..];
        self.opens += extra
            .iter()
            .filter(|lexeme| lexeme.kind == Kind::TripleOpen)
            .count();
    }

    /// The last token, when more input could change it.
    pub(crate) fn pop_open(&mut self) -> Option<Lexeme> {
        if self.len() > 0 && self.items.last().is_some_and(|lexeme| lexeme.open) {
            let lexeme = self.items.pop().expect("a last token");
            self.opens -= usize::from(lexeme.kind == Kind::TripleOpen);
            return Some(lexeme);
        }
        None
    }

    /// Whether a parsing step can run without running out of tokens:
    /// enough are scanned ahead, counting a triple term ahead in full.
    #[inline]
    pub(crate) fn suffice(&self) -> bool {
        if self.opens == 0 {
            return self.len() >= Self::STEP;
        }
        let mut depth = 0usize;
        let mut outside = 0;
        for (index, lexeme) in self.items[self.head..].iter().enumerate() {
            if outside >= Self::STEP || index >= Self::STEP + Self::TRIPLE_TERM {
                return true;
            }
            match lexeme.kind {
                Kind::TripleOpen => depth += 1,
                Kind::TripleClose => depth = depth.saturating_sub(1),
                _ if depth == 0 => outside += 1,
                _ => {}
            }
        }
        false
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut Lexeme> {
        self.items[self.head..].iter_mut()
    }
}

/// A saved place in the token queue.
#[derive(Clone, Copy)]
pub(crate) struct LexemePosition {
    taken: usize,
    opens: usize,
    len: usize,
}
