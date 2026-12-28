//! Reading input into the window: the only place the reader waits.

use std::{pin::Pin, task::Poll};

use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};

use super::Window;
use crate::ReadError;

impl Window {
    /// Make room, then wait for more input and scan it.
    pub(crate) async fn refill<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut R,
    ) -> Result<(), ReadError> {
        if let Some(error) = self.source_failure.take() {
            return Err(ReadError::Io(error));
        }
        self.make_room();
        let room = self.bytes.len() - self.filled;
        let read = source
            .read(&mut self.bytes[self.filled..])
            .await
            .map_err(ReadError::Io)?;
        self.plan.received(read, room);
        self.received(read);
        Ok(())
    }

    /// Read more input if the source has it now, without waiting, and scan
    /// it. Returns whether the window changed.
    ///
    /// A failure of the source is kept for [`Window::refill`]: the bytes read
    /// before it may complete a step. Whether that step is reported would
    /// otherwise depend on how soon the source answers.
    pub(crate) async fn refill_ready<R: AsyncRead + Unpin>(&mut self, source: &mut R) -> bool {
        if self.source_failure.is_some() {
            return false;
        }
        self.make_room();
        let room = self.bytes.len() - self.filled;
        let mut buffer = ReadBuf::new(&mut self.bytes[self.filled..]);
        let polled = std::future::poll_fn(|cx| {
            Poll::Ready(Pin::new(&mut *source).poll_read(cx, &mut buffer))
        })
        .await;
        let read = buffer.filled().len();
        match polled {
            Poll::Pending => {
                self.plan.offered(room);
                // Scan again the open token that making room gave back.
                self.scan();
                false
            }
            Poll::Ready(Err(error)) => {
                self.source_failure = Some(error);
                self.scan();
                false
            }
            Poll::Ready(Ok(())) => {
                self.plan.received(read, room);
                self.received(read);
                true
            }
        }
    }

    fn received(&mut self, read: usize) {
        if read == 0 {
            self.eof = true;
        }
        self.filled += read;
        self.scan();
    }

    /// Give the last token back to the scanner if more input could change
    /// it, then free the window's front and, if it is still full, its gaps,
    /// growing it only when the untaken tokens fill it.
    fn make_room(&mut self) {
        if let Some(open) = self.lexemes.pop_open() {
            self.scanned = open.start();
            if let Some(capture) = &mut self.capture {
                capture.untoken();
            }
        }
        let keep = self
            .lexemes
            .get(0)
            .map_or(self.scanned, |first| first.start().min(self.scanned));
        self.keep_item_place();
        self.lexemes.lose_taken();
        if keep > 0 {
            self.places.drop_front(&self.bytes, keep);
            self.bytes.copy_within(keep..self.filled, 0);
            for lexeme in self.lexemes.iter_mut() {
                lexeme.shift(keep);
            }
            self.scanned -= keep;
            self.filled -= keep;
        }
        self.fit_plan();
        if self.filled < self.bytes.len() {
            return;
        }
        self.squeeze();
        if self.filled == self.bytes.len() {
            let grown = self.bytes.len() * 2;
            self.bytes.resize(grown, 0);
        }
    }

    /// Grow the window to its planned size; an unused one left by a reader
    /// with a larger budget is cut to the budget.
    fn fit_plan(&mut self) {
        if self.filled == 0 && self.bytes.len() > self.plan.max() {
            self.bytes.truncate(self.plan.max());
            self.bytes.shrink_to_fit();
        }
        if self.bytes.len() < self.plan.size() {
            self.bytes
                .reserve_exact(self.plan.size() - self.bytes.len());
            self.bytes.resize(self.plan.size(), 0);
        }
    }

    /// Pack the untaken tokens' text together, dropping the whitespace and
    /// comments between them. A token without text keeps one byte, so that
    /// each has a place of its own. Tokens packed before stay where they are.
    fn squeeze(&mut self) {
        let mut write = 0;
        let mut read = 0;
        for lexeme in self.lexemes.iter_mut() {
            let start = lexeme.start();
            let length = lexeme.text().len().max(1);
            if start != write {
                self.places.drop_between(&self.bytes, read..start, write);
                self.bytes.copy_within(start..start + length, write);
                lexeme.relocate(write);
            }
            write += length;
            read = start + length;
        }
        if write == self.scanned {
            return;
        }
        self.places
            .drop_between(&self.bytes, read..self.scanned, write);
        self.bytes.copy_within(self.scanned..self.filled, write);
        self.filled = write + (self.filled - self.scanned);
        self.scanned = write;
    }
}
