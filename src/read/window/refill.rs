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
        self.make_room();
        let read = source
            .read(&mut self.bytes[self.filled..])
            .await
            .map_err(ReadError::Io)?;
        self.received(read);
        Ok(())
    }

    /// Read more input if the source has it now, without waiting, and scan
    /// it. Returns whether the window changed.
    pub(crate) async fn refill_ready<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut R,
    ) -> Result<bool, ReadError> {
        self.make_room();
        let mut buffer = ReadBuf::new(&mut self.bytes[self.filled..]);
        let polled = std::future::poll_fn(|cx| {
            Poll::Ready(Pin::new(&mut *source).poll_read(cx, &mut buffer))
        })
        .await;
        let read = buffer.filled().len();
        match polled {
            Poll::Pending => {
                // Scan again the open token that making room gave back.
                self.scan();
                Ok(false)
            }
            Poll::Ready(Err(error)) => Err(ReadError::Io(error)),
            Poll::Ready(Ok(())) => {
                self.received(read);
                Ok(true)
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
        }
        let keep = self
            .lexemes
            .get(0)
            .map_or(self.scanned, |first| first.start().min(self.scanned));
        if keep > 0 {
            self.bytes.copy_within(keep..self.filled, 0);
            for lexeme in self.lexemes.iter_mut() {
                lexeme.shift(keep);
            }
            self.scanned -= keep;
            self.filled -= keep;
        }
        if self.filled < self.bytes.len() {
            return;
        }
        self.squeeze();
        if self.filled == self.bytes.len() {
            let grown = self.bytes.len() * 2;
            self.bytes.resize(grown, 0);
        }
    }

    /// Pack the untaken tokens' text together, dropping the whitespace and
    /// comments between them.
    fn squeeze(&mut self) {
        let mut write = 0;
        for lexeme in self.lexemes.iter_mut() {
            let text = lexeme.text();
            let length = text.len();
            self.bytes.copy_within(text, write);
            lexeme.relocate(write);
            write += length;
        }
        self.bytes.copy_within(self.scanned..self.filled, write);
        self.filled = write + (self.filled - self.scanned);
        self.scanned = write;
    }
}
