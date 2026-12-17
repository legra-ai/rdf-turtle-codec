use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

mod text;
mod words;

pub(crate) use text::{Delimited, decode, decode_into, is_plain_name_byte};

use crate::{ReadError, read_scan::BufferedScan, read_store::TextPool};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Iri(String),
    String(String),
    LongString(String),
    Word(String),
    Symbol(u8),
    Datatype,
    AnonymousBlank,
    TripleOpen,
    ReifiedOpen,
    ReifiedClose,
    AnnotationClose,
    End,
}

pub(super) struct Lexer<R> {
    input: BufReader<R>,
    limit: usize,
    trailing_dot: bool,
    pending_word: Option<(u8, Option<u8>)>,
    /// Buffers for token text, shared with the reader's term store.
    pub(crate) pool: TextPool,
}

impl<R: AsyncRead + Unpin> Lexer<R> {
    pub(super) fn new(input: R, ahead: usize, limit: usize) -> Self {
        Self {
            input: BufReader::with_capacity(ahead, input),
            limit,
            trailing_dot: false,
            pending_word: None,
            pool: TextPool::new(),
        }
    }

    async fn peek(&mut self) -> Result<Option<u8>, ReadError> {
        Ok(self
            .input
            .fill_buf()
            .await
            .map_err(ReadError::Io)?
            .first()
            .copied())
    }

    /// Return a consumed token's buffer for the next token.
    pub(super) fn recycle(&mut self, text: String) {
        self.pool.give(text);
    }

    fn take(&mut self) {
        self.input.consume(1);
    }

    /// Consume the whitespace run at the front of the buffered input in one
    /// step instead of one byte per poll.
    async fn skip_blank_run(&mut self) -> Result<(), ReadError> {
        let buffered = self.input.fill_buf().await.map_err(ReadError::Io)?;
        let blank = buffered
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
            .unwrap_or(buffered.len());
        self.input.consume(blank);
        Ok(())
    }

    /// Append the run of buffered bytes that `accepts` admits with one copy,
    /// refilling the buffer at its end. Returns the first rejected byte, left
    /// unconsumed, or `None` at EOF.
    async fn copy_run(
        &mut self,
        output: &mut Vec<u8>,
        accepts: impl Fn(u8) -> bool,
    ) -> Result<Option<u8>, ReadError> {
        loop {
            let buffered = self.input.fill_buf().await.map_err(ReadError::Io)?;
            let Some(&first) = buffered.first() else {
                return Ok(None);
            };
            if !accepts(first) {
                return Ok(Some(first));
            }
            let run = buffered
                .iter()
                .position(|&byte| !accepts(byte))
                .unwrap_or(buffered.len());
            if run > self.limit - output.len() {
                return Err(ReadError::TokenLimit { limit: self.limit });
            }
            output.extend_from_slice(&buffered[..run]);
            self.input.consume(run);
        }
    }

    fn append(&mut self, output: &mut Vec<u8>, byte: u8) -> Result<(), ReadError> {
        self.append_consumed(output, byte)?;
        self.take();
        Ok(())
    }

    fn append_consumed(&self, output: &mut Vec<u8>, byte: u8) -> Result<(), ReadError> {
        if output.len() >= self.limit {
            return Err(ReadError::TokenLimit { limit: self.limit });
        }
        output.push(byte);
        Ok(())
    }

    async fn significant_byte(&mut self) -> Result<Option<u8>, ReadError> {
        while let Some(byte) = self.peek().await? {
            match byte {
                b' ' | b'\t' | b'\n' | b'\r' => self.skip_blank_run().await?,
                b'#' => {
                    let mut comment = self.pool.take_bytes();
                    while let Some(byte) = self.peek().await? {
                        if matches!(byte, b'\r' | b'\n') {
                            break;
                        }
                        self.append(&mut comment, byte)?;
                    }
                    let valid = std::str::from_utf8(&comment).is_ok();
                    self.pool.give_bytes(comment);
                    if !valid {
                        return Err(ReadError::Syntax("UTF-8 comment"));
                    }
                }
                _ => return Ok(Some(byte)),
            }
        }
        Ok(None)
    }

    /// The next token when the read-ahead buffer holds all of it, without
    /// awaiting; `None` when reading must go on asynchronously.
    pub(super) fn next_buffered(&mut self, numeric_position: bool) -> Option<Token> {
        if self.trailing_dot || self.pending_word.is_some() {
            return None;
        }
        let scan = BufferedScan::new(self.input.buffer(), self.limit);
        let scanned = scan.token(numeric_position, &mut self.pool)?;
        self.input.consume(scanned.consumed);
        Some(scanned.token)
    }

    pub(super) async fn next(&mut self, numeric_position: bool) -> Result<Token, ReadError> {
        if std::mem::take(&mut self.trailing_dot) {
            return Ok(Token::Symbol(b'.'));
        }
        if let Some((head, sign)) = self.pending_word.take() {
            let mut prefix = self.pool.take_bytes();
            prefix.push(head);
            if let Some(sign) = sign {
                self.append_consumed(&mut prefix, sign)?;
            }
            return self.word(prefix).await;
        }
        let scan = BufferedScan::new(self.input.buffer(), self.limit);
        if let Some(scanned) = scan.token(numeric_position, &mut self.pool) {
            self.input.consume(scanned.consumed);
            return Ok(scanned.token);
        }
        let Some(byte) = self.significant_byte().await? else {
            return Ok(Token::End);
        };
        match byte {
            b'<' => {
                self.take();
                if self.peek().await? == Some(b'<') {
                    self.take();
                    if self.peek().await? != Some(b'(') {
                        return Ok(Token::ReifiedOpen);
                    }
                    self.take();
                    return Ok(Token::TripleOpen);
                }
                self.delimited(b'>', Delimited::Iri).await.map(Token::Iri)
            }
            quote @ (b'"' | b'\'') => {
                self.take();
                self.string(quote).await
            }
            b'@' => self.at_word().await,
            b'^' => {
                self.take();
                if self.peek().await? != Some(b'^') {
                    return Err(ReadError::Syntax("datatype marker"));
                }
                self.take();
                Ok(Token::Datatype)
            }
            b'.' if numeric_position => {
                self.take();
                if self.peek().await?.is_some_and(|next| next.is_ascii_digit()) {
                    let mut bytes = self.pool.take_bytes();
                    bytes.push(b'.');
                    return self.numeric_word(bytes).await;
                }
                Ok(Token::Symbol(b'.'))
            }
            b'0'..=b'9' | b'+' | b'-' if numeric_position => {
                let bytes = self.pool.take_bytes();
                self.numeric_word(bytes).await
            }
            b'.' | b'{' | b'}' | b',' | b';' | b'(' | b')' => {
                self.take();
                Ok(Token::Symbol(byte))
            }
            b'[' => {
                self.take();
                match self.significant_byte().await? {
                    Some(b']') => {
                        self.take();
                        Ok(Token::AnonymousBlank)
                    }
                    Some(_) => Ok(Token::Symbol(b'[')),
                    None => Err(ReadError::Syntax("closing blank-node bracket")),
                }
            }
            b']' => {
                self.take();
                Ok(Token::Symbol(b']'))
            }
            b'>' => {
                self.triple_close_suffix().await?;
                Ok(Token::ReifiedClose)
            }
            b'~' => {
                self.take();
                Ok(Token::Symbol(b'~'))
            }
            b'|' => {
                self.take();
                if self.peek().await? != Some(b'}') {
                    return Err(ReadError::Syntax("annotation closing delimiter"));
                }
                self.take();
                Ok(Token::AnnotationClose)
            }
            _ => {
                let bytes = self.pool.take_bytes();
                self.word(bytes).await
            }
        }
    }

    // The parser has already consumed the closing parenthesis. Do not skip
    // trivia because the triple term's final delimiter is one literal token.
    pub(super) async fn triple_close_suffix(&mut self) -> Result<(), ReadError> {
        for _ in 0..2 {
            if self.peek().await? != Some(b'>') {
                return Err(ReadError::Syntax(
                    "contiguous triple term closing delimiter",
                ));
            }
            self.take();
        }
        Ok(())
    }

    pub(super) async fn annotation_open_suffix(&mut self) -> Result<(), ReadError> {
        if self.peek().await? != Some(b'|') {
            return Err(ReadError::Syntax("annotation opening delimiter"));
        }
        self.take();
        Ok(())
    }
}
