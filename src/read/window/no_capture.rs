//! Stands in for the capture of comments where the feature is off.

use std::convert::Infallible;

use super::Window;
use crate::ReadError;

/// Never there.
pub(crate) struct Capture(Infallible);

impl Capture {
    pub(super) fn token(&mut self, _: &[u8]) {
        match self.0 {}
    }

    pub(super) fn untoken(&mut self) {
        match self.0 {}
    }

    pub(super) fn text(&mut self, _: &str, _: bool) -> Result<(), ReadError> {
        match self.0 {}
    }
}

impl Window {
    pub(super) const fn note_space(&self, _: usize) {}

    pub(super) const fn capture_start(&self) {}

    #[inline]
    #[expect(clippy::unused_self, reason = "the same call as with the feature")]
    pub(crate) const fn number(&self) -> u64 {
        0
    }
}
