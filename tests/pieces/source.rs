//! A source that delivers a document in pieces, and has nothing after each.

use std::{
    collections::VecDeque,
    io,
    pin::Pin,
    task::{Context, Poll},
};

use tokio::io::{AsyncRead, ReadBuf};

pub struct Pieces<'a> {
    rest: VecDeque<&'a [u8]>,
    has_paused: bool,
}

impl<'a> Pieces<'a> {
    pub fn new(pieces: impl IntoIterator<Item = &'a [u8]>) -> Self {
        Self {
            rest: pieces.into_iter().collect(),
            has_paused: false,
        }
    }
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !std::mem::replace(&mut self.has_paused, true) {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let Some(piece) = self.rest.front_mut() else {
            return Poll::Ready(Ok(()));
        };
        let count = piece.len().min(buffer.remaining());
        let (now, rest) = piece.split_at(count);
        buffer.put_slice(now);
        *piece = rest;
        if rest.is_empty() {
            self.rest.pop_front();
            self.has_paused = false;
        }
        Poll::Ready(Ok(()))
    }
}
