use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::{ReadError, read_scan::BufferedScan};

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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delimited {
    Iri,
    Short,
    Long,
}

impl Delimited {
    /// Whether `byte` is ordinary payload inside this token: neither the
    /// closing delimiter, an escape, nor a byte the token forbids.
    pub(crate) fn is_plain(self, byte: u8, end: u8) -> bool {
        byte != end
            && byte != b'\\'
            && match self {
                Self::Long => true,
                Self::Short => !matches!(byte, b'\n' | b'\r'),
                Self::Iri => {
                    byte > b' ' && !matches!(byte, b'<' | b'"' | b'{' | b'}' | b'|' | b'^' | b'`')
                }
            }
    }
}

/// A prefixed-name or keyword byte copied verbatim: not a token boundary,
/// an escape, or a dot (whose meaning depends on what follows).
pub(crate) fn is_plain_name_byte(byte: u8) -> bool {
    !matches!(
        byte,
        b' ' | b'\t'
            | b'\n'
            | b'\r'
            | b'#'
            | b'{'
            | b'}'
            | b','
            | b';'
            | b'<'
            | b'>'
            | b'^'
            | b'"'
            | b'\''
            | b'('
            | b')'
            | b'['
            | b']'
            | b'|'
            | b'~'
            | b'\\'
            | b'.'
    )
}

pub(super) struct Lexer<R> {
    input: BufReader<R>,
    limit: usize,
    trailing_dot: bool,
    pending_word: Option<(u8, Option<u8>)>,
    spare_word: String,
}

impl<R: AsyncRead + Unpin> Lexer<R> {
    pub(super) fn new(input: R, ahead: usize, limit: usize) -> Self {
        Self {
            input: BufReader::with_capacity(ahead, input),
            limit,
            trailing_dot: false,
            pending_word: None,
            spare_word: String::new(),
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

    /// An empty buffer for a name, reusing the last recycled one.
    fn word_buffer(&mut self) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.spare_word).into_bytes();
        bytes.clear();
        bytes
    }

    /// Return a consumed name token's buffer for the next name.
    pub(super) fn recycle_word(&mut self, word: String) {
        self.spare_word = word;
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
                    let mut comment = Vec::new();
                    while let Some(byte) = self.peek().await? {
                        if matches!(byte, b'\r' | b'\n') {
                            break;
                        }
                        self.append(&mut comment, byte)?;
                    }
                    std::str::from_utf8(&comment)
                        .map_err(|_| ReadError::Syntax("UTF-8 comment"))?;
                }
                _ => return Ok(Some(byte)),
            }
        }
        Ok(None)
    }

    pub(super) async fn next(&mut self, numeric_position: bool) -> Result<Token, ReadError> {
        if std::mem::take(&mut self.trailing_dot) {
            return Ok(Token::Symbol(b'.'));
        }
        if let Some((head, sign)) = self.pending_word.take() {
            let mut prefix = vec![head];
            if let Some(sign) = sign {
                self.append_consumed(&mut prefix, sign)?;
            }
            return self.word(prefix).await;
        }
        let scan = BufferedScan::new(self.input.buffer(), self.limit);
        if let Some(scanned) = scan.token(numeric_position, &mut self.spare_word) {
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
                    return self.numeric_word(vec![b'.']).await;
                }
                Ok(Token::Symbol(b'.'))
            }
            b'0'..=b'9' | b'+' | b'-' if numeric_position => self.numeric_word(Vec::new()).await,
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
                let bytes = self.word_buffer();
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

    // rdf-winnow validates the complete numeric token. This scanner only
    // decides where it ends so that adjacent grammar tokens stay available.
    async fn numeric_word(&mut self, mut bytes: Vec<u8>) -> Result<Token, ReadError> {
        let leading_dot = !bytes.is_empty();
        if !leading_dot && let Some(sign @ (b'+' | b'-')) = self.peek().await? {
            self.append(&mut bytes, sign)?;
        }
        self.ascii_run(&mut bytes, u8::is_ascii_digit).await?;

        let mut pending_dot = false;
        if !leading_dot && self.peek().await? == Some(b'.') {
            self.take();
            if self.peek().await?.is_some_and(|byte| byte.is_ascii_digit()) {
                self.append_consumed(&mut bytes, b'.')?;
                self.ascii_run(&mut bytes, u8::is_ascii_digit).await?;
            } else {
                pending_dot = true;
            }
        }

        if bytes.last().is_some_and(u8::is_ascii_digit)
            && let Some(exponent @ (b'e' | b'E')) = self.peek().await?
        {
            self.take();
            let sign = self
                .peek()
                .await?
                .filter(|byte| matches!(byte, b'+' | b'-'));
            if sign.is_some() {
                self.take();
            }
            if self.peek().await?.is_some_and(|byte| byte.is_ascii_digit()) {
                if pending_dot {
                    self.append_consumed(&mut bytes, b'.')?;
                    pending_dot = false;
                }
                self.append_consumed(&mut bytes, exponent)?;
                if let Some(sign) = sign {
                    self.append_consumed(&mut bytes, sign)?;
                }
                self.ascii_run(&mut bytes, u8::is_ascii_digit).await?;
            } else {
                // e, E or e- can begin a prefixed name after a statement
                // terminator. Keep the consumed prefix for the next call.
                self.pending_word = Some((exponent, sign));
            }
        }
        if pending_dot {
            if self.pending_word.is_none() && self.peek().await? == Some(b'.') {
                return Err(ReadError::Syntax("duplicate statement period"));
            }
            self.trailing_dot = true;
        }
        Ok(Token::Word(
            String::from_utf8(bytes).expect("numeric tokens are ASCII"),
        ))
    }

    // At-sign directives share their lexical prefix with LANGTAG/LANG_DIR.
    // Stop at the grammar boundary rather than absorbing adjacent RDF terms
    // such as PNAME_NS in `@prefix:` or PNAME_LN in `"x"@en:item`.
    async fn at_word(&mut self) -> Result<Token, ReadError> {
        let mut bytes = Vec::new();
        self.append(&mut bytes, b'@')?;
        self.ascii_run(&mut bytes, u8::is_ascii_alphabetic).await?;
        while self.peek().await? == Some(b'-') {
            self.append(&mut bytes, b'-')?;
            if self.peek().await? == Some(b'-') {
                self.append(&mut bytes, b'-')?;
                self.ascii_run(&mut bytes, u8::is_ascii_alphabetic).await?;
                break;
            }
            self.ascii_run(&mut bytes, u8::is_ascii_alphanumeric)
                .await?;
        }
        Ok(Token::Word(
            String::from_utf8(bytes).expect("at-sign tokens are ASCII"),
        ))
    }

    async fn ascii_run(
        &mut self,
        bytes: &mut Vec<u8>,
        accepts: fn(&u8) -> bool,
    ) -> Result<(), ReadError> {
        self.copy_run(bytes, |byte| accepts(&byte)).await?;
        Ok(())
    }

    async fn word(&mut self, mut bytes: Vec<u8>) -> Result<Token, ReadError> {
        let mut last_escaped = false;
        while let Some(byte) = self.peek().await? {
            if is_plain_name_byte(byte) {
                last_escaped = false;
                self.copy_run(&mut bytes, is_plain_name_byte).await?;
                continue;
            }
            if matches!(
                byte,
                b' ' | b'\t'
                    | b'\n'
                    | b'\r'
                    | b'#'
                    | b'{'
                    | b'}'
                    | b','
                    | b';'
                    | b'<'
                    | b'>'
                    | b'^'
                    | b'"'
                    | b'\''
                    | b'('
                    | b')'
                    | b'['
                    | b']'
                    | b'|'
                    | b'~'
            ) {
                break;
            }
            last_escaped = byte == b'\\';
            if last_escaped {
                self.append(&mut bytes, byte)?;
                let escaped = self
                    .peek()
                    .await?
                    .ok_or(ReadError::Syntax("local name escape"))?;
                self.append(&mut bytes, escaped)?;
            } else if bytes.len() == self.limit && byte == b'.' {
                // A final dot is punctuation, not part of the name.
                bytes.push(byte);
                self.take();
            } else {
                self.append(&mut bytes, byte)?;
            }
        }
        if !last_escaped && bytes.last() == Some(&b'.') {
            bytes.pop();
            self.trailing_dot = true;
        }
        String::from_utf8(bytes)
            .map(Token::Word)
            .map_err(|_| ReadError::Syntax("UTF-8 name"))
    }

    async fn string(&mut self, quote: u8) -> Result<Token, ReadError> {
        if self.peek().await? == Some(quote) {
            self.take();
            if self.peek().await? != Some(quote) {
                return Ok(Token::String(String::new()));
            }
            self.take();
            return self
                .delimited(quote, Delimited::Long)
                .await
                .map(Token::LongString);
        }
        self.delimited(quote, Delimited::Short)
            .await
            .map(Token::String)
    }

    async fn delimited(&mut self, end: u8, kind: Delimited) -> Result<String, ReadError> {
        let mut bytes = Vec::new();
        let mut quotes = 0;
        loop {
            let byte = self
                .peek()
                .await?
                .ok_or(ReadError::Syntax("closing token delimiter"))?;
            if byte == end {
                self.take();
                if kind != Delimited::Long || quotes == 2 {
                    return decode(bytes, kind != Delimited::Iri);
                }
                // Up to two quotes can be payload when followed by another character.
                quotes += 1;
                continue;
            }
            if quotes > self.limit - bytes.len() {
                return Err(ReadError::TokenLimit { limit: self.limit });
            }
            bytes.resize(bytes.len() + quotes, end);
            quotes = 0;
            let plain = |byte: u8| kind.is_plain(byte, end);
            if plain(byte) {
                self.copy_run(&mut bytes, plain).await?;
                continue;
            }
            if kind != Delimited::Long && matches!(byte, b'\n' | b'\r')
                || kind == Delimited::Iri
                    && (byte <= b' '
                        || matches!(byte, b'<' | b'"' | b'{' | b'}' | b'|' | b'^' | b'`'))
            {
                return Err(ReadError::Syntax("character within IRI or short string"));
            }
            self.append(&mut bytes, byte)?;
            if byte == b'\\' {
                let escaped = self
                    .peek()
                    .await?
                    .ok_or(ReadError::Syntax("escaped character"))?;
                self.append(&mut bytes, escaped)?;
            }
        }
    }
}

/// The token text with its escapes removed. Text without escapes keeps
/// the scanned buffer instead of copying it.
pub(crate) fn decode(scanned: Vec<u8>, literal: bool) -> Result<String, ReadError> {
    if !scanned.contains(&b'\\') {
        return String::from_utf8(scanned).map_err(|_| ReadError::Syntax("UTF-8 token"));
    }
    let mut bytes = scanned.as_slice();
    let mut value = String::with_capacity(bytes.len());
    while let Some(i) = bytes.iter().position(|&byte| byte == b'\\') {
        value.push_str(utf8(&bytes[..i])?);
        let escape = *bytes
            .get(i + 1)
            .ok_or(ReadError::Syntax("escaped character"))?;
        bytes = &bytes[i + 2..];
        match escape {
            b'u' | b'U' => {
                let width = if escape == b'u' { 4 } else { 8 };
                let digits = bytes
                    .get(..width)
                    .ok_or(ReadError::Syntax("Unicode escape"))?;
                if !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(ReadError::Syntax("Unicode escape"));
                }
                let code = u32::from_str_radix(utf8(digits)?, 16)
                    .map_err(|_| ReadError::Syntax("Unicode escape"))?;
                value.push(char::from_u32(code).ok_or(ReadError::Syntax("Unicode scalar"))?);
                bytes = &bytes[width..];
            }
            escape if literal => value.push(match escape {
                b't' => '\t',
                b'b' => '\u{8}',
                b'n' => '\n',
                b'r' => '\r',
                b'f' => '\u{c}',
                b'"' => '"',
                b'\'' => '\'',
                b'\\' => '\\',
                _ => return Err(ReadError::Syntax("string escape")),
            }),
            _ => return Err(ReadError::Syntax("IRI Unicode escape")),
        }
    }
    value.push_str(utf8(bytes)?);
    Ok(value)
}

fn utf8(bytes: &[u8]) -> Result<&str, ReadError> {
    std::str::from_utf8(bytes).map_err(|_| ReadError::Syntax("UTF-8 token"))
}
