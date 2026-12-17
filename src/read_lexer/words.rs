//! Byte-wise scanning of names, numbers, language tags, strings and IRIs.

use tokio::io::AsyncRead;

use super::{Delimited, Lexer, Token, decode, is_plain_name_byte};
use crate::ReadError;

impl<R: AsyncRead + Unpin> Lexer<R> {
    // rdf-winnow validates the complete numeric token. This scanner only
    // decides where it ends so that adjacent grammar tokens stay available.
    pub(super) async fn numeric_word(&mut self, mut bytes: Vec<u8>) -> Result<Token, ReadError> {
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
    pub(super) async fn at_word(&mut self) -> Result<Token, ReadError> {
        let mut bytes = self.pool.take_bytes();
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

    pub(super) async fn ascii_run(
        &mut self,
        bytes: &mut Vec<u8>,
        accepts: fn(&u8) -> bool,
    ) -> Result<(), ReadError> {
        self.copy_run(bytes, |byte| accepts(&byte)).await?;
        Ok(())
    }

    pub(super) async fn word(&mut self, mut bytes: Vec<u8>) -> Result<Token, ReadError> {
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

    pub(super) async fn string(&mut self, quote: u8) -> Result<Token, ReadError> {
        if self.peek().await? == Some(quote) {
            self.take();
            if self.peek().await? != Some(quote) {
                return Ok(Token::String(self.pool.take()));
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

    pub(super) async fn delimited(
        &mut self,
        end: u8,
        kind: Delimited,
    ) -> Result<String, ReadError> {
        let mut bytes = self.pool.take_bytes();
        let mut quotes = 0;
        loop {
            let byte = self
                .peek()
                .await?
                .ok_or(ReadError::Syntax("closing token delimiter"))?;
            if byte == end {
                self.take();
                if kind != Delimited::Long || quotes == 2 {
                    return decode(bytes, kind != Delimited::Iri, &mut self.pool);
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
