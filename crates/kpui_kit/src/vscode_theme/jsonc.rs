// @author kongweiguang
#![deny(unsafe_code)]

//! Bounded recursive JSONC syntax reader used only by the VS Code theme boundary.

use crate::ThemeParseError;

const MAX_JSON_DEPTH: usize = 128;

/// Parsed JSON value retaining its first source line for later recoverable diagnostics.
#[derive(Debug)]
pub(super) struct Value {
    line: usize,
    kind: ValueKind,
}

impl Value {
    /// Returns the source line at which this value began.
    pub(super) const fn line(&self) -> usize {
        self.line
    }

    /// Returns object members when the value is an object.
    pub(super) fn as_object(&self) -> Option<&[(String, Self)]> {
        match &self.kind {
            ValueKind::Object(members) => Some(members),
            _ => None,
        }
    }

    /// Returns array elements when the value is an array.
    pub(super) fn as_array(&self) -> Option<&[Self]> {
        match &self.kind {
            ValueKind::Array(values) => Some(values),
            _ => None,
        }
    }

    /// Returns string content when the value is a string.
    pub(super) fn as_str(&self) -> Option<&str> {
        match &self.kind {
            ValueKind::String(value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug)]
enum ValueKind {
    Object(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    Number,
    Boolean,
    Null,
}

/// Parses one complete JSONC document after stripping an optional UTF-8 BOM.
pub(super) fn parse(source: &str) -> Result<Value, ThemeParseError> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut parser = Parser {
        source,
        offset: 0,
        line: 1,
        column: 1,
        last_was_cr: false,
    };
    parser.skip_trivia()?;
    let value = parser.parse_value(0)?;
    parser.skip_trivia()?;
    if !parser.is_eof() {
        return Err(parser.error("unexpected characters after the root value"));
    }
    Ok(value)
}

struct Parser<'source> {
    source: &'source str,
    offset: usize,
    line: usize,
    column: usize,
    last_was_cr: bool,
}

impl Parser<'_> {
    /// Parses a JSON value while rejecting nesting deep enough to exhaust the process stack.
    fn parse_value(&mut self, depth: usize) -> Result<Value, ThemeParseError> {
        self.skip_trivia()?;
        if depth > MAX_JSON_DEPTH {
            return Err(self.error("maximum JSON nesting depth exceeded"));
        }
        let line = self.line;
        let kind = match self.peek_char() {
            Some('{') => self.parse_object(depth)?,
            Some('[') => self.parse_array(depth)?,
            Some('"') => ValueKind::String(self.parse_string()?),
            Some('t') => {
                self.parse_literal("true")?;
                ValueKind::Boolean
            }
            Some('f') => {
                self.parse_literal("false")?;
                ValueKind::Boolean
            }
            Some('n') => {
                self.parse_literal("null")?;
                ValueKind::Null
            }
            Some('-' | '0'..='9') => {
                self.parse_number()?;
                ValueKind::Number
            }
            Some(_) => return Err(self.error("expected a JSON value")),
            None => return Err(self.error("unexpected end of input while reading a value")),
        };
        Ok(Value { line, kind })
    }

    /// Parses an object and accepts a comma immediately before its closing brace.
    fn parse_object(&mut self, depth: usize) -> Result<ValueKind, ThemeParseError> {
        self.expect_ascii(b'{', "expected '{'")?;
        self.skip_trivia()?;
        let mut members = Vec::new();
        if self.consume_ascii(b'}') {
            return Ok(ValueKind::Object(members));
        }
        loop {
            self.skip_trivia()?;
            if self.peek_char() != Some('"') {
                return Err(self.error("expected a quoted object key"));
            }
            let key = self.parse_string()?;
            self.skip_trivia()?;
            self.expect_ascii(b':', "expected ':' after object key")?;
            let value = self.parse_value(depth + 1)?;
            members.push((key, value));
            self.skip_trivia()?;
            if self.consume_ascii(b'}') {
                return Ok(ValueKind::Object(members));
            }
            self.expect_ascii(b',', "expected ',' or '}' after object member")?;
            self.skip_trivia()?;
            if self.consume_ascii(b'}') {
                return Ok(ValueKind::Object(members));
            }
        }
    }

    /// Parses an array and accepts a comma immediately before its closing bracket.
    fn parse_array(&mut self, depth: usize) -> Result<ValueKind, ThemeParseError> {
        self.expect_ascii(b'[', "expected '['")?;
        self.skip_trivia()?;
        let mut values = Vec::new();
        if self.consume_ascii(b']') {
            return Ok(ValueKind::Array(values));
        }
        loop {
            values.push(self.parse_value(depth + 1)?);
            self.skip_trivia()?;
            if self.consume_ascii(b']') {
                return Ok(ValueKind::Array(values));
            }
            self.expect_ascii(b',', "expected ',' or ']' after array item")?;
            self.skip_trivia()?;
            if self.consume_ascii(b']') {
                return Ok(ValueKind::Array(values));
            }
        }
    }

    /// Decodes JSON escapes and combines valid UTF-16 surrogate pairs into Unicode scalars.
    fn parse_string(&mut self) -> Result<String, ThemeParseError> {
        self.expect_ascii(b'"', "expected string")?;
        let mut output = String::new();
        loop {
            let line = self.line;
            let column = self.column;
            let Some(character) = self.take_char() else {
                return Err(self.error("unterminated string"));
            };
            match character {
                '"' => return Ok(output),
                '\\' => self.push_escape(&mut output)?,
                value if (value as u32) < 0x20 => {
                    return Err(ThemeParseError::new(
                        "unescaped control character in string",
                        line,
                        column,
                    ));
                }
                value => output.push(value),
            }
        }
    }

    /// Decodes one standard JSON escape after the leading backslash has been consumed.
    fn push_escape(&mut self, output: &mut String) -> Result<(), ThemeParseError> {
        let Some(escape) = self.take_char() else {
            return Err(self.error("unterminated string escape"));
        };
        match escape {
            '"' => output.push('"'),
            '\\' => output.push('\\'),
            '/' => output.push('/'),
            'b' => output.push('\u{08}'),
            'f' => output.push('\u{0c}'),
            'n' => output.push('\n'),
            'r' => output.push('\r'),
            't' => output.push('\t'),
            'u' => self.push_unicode_escape(output)?,
            _ => return Err(self.error("invalid string escape")),
        }
        Ok(())
    }

    /// Parses one Unicode escape, requiring a low surrogate after every high surrogate.
    fn push_unicode_escape(&mut self, output: &mut String) -> Result<(), ThemeParseError> {
        let first = self.parse_hex_quad()?;
        let scalar = match first {
            0xd800..=0xdbff => {
                if !self.consume_ascii(b'\\') || !self.consume_ascii(b'u') {
                    return Err(self.error("high surrogate must be followed by a low surrogate"));
                }
                let second = self.parse_hex_quad()?;
                if !(0xdc00..=0xdfff).contains(&second) {
                    return Err(self.error("invalid low surrogate"));
                }
                0x10000_u32 + ((u32::from(first - 0xd800) << 10) | u32::from(second - 0xdc00))
            }
            0xdc00..=0xdfff => return Err(self.error("unpaired low surrogate")),
            value => u32::from(value),
        };
        let Some(character) = char::from_u32(scalar) else {
            return Err(self.error("invalid Unicode scalar value"));
        };
        output.push(character);
        Ok(())
    }

    /// Reads exactly four hexadecimal digits as one UTF-16 code unit.
    fn parse_hex_quad(&mut self) -> Result<u16, ThemeParseError> {
        let mut value = 0_u16;
        for _ in 0..4 {
            let Some(character) = self.take_char() else {
                return Err(self.error("incomplete Unicode escape"));
            };
            let Some(digit) = character.to_digit(16) else {
                return Err(self.error("invalid hexadecimal digit in Unicode escape"));
            };
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    /// Validates JSON number grammar without allocating or converting the numeric value.
    fn parse_number(&mut self) -> Result<(), ThemeParseError> {
        self.consume_ascii(b'-');
        match self.peek_byte() {
            Some(b'0') => {
                self.consume_ascii(b'0');
                if self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                    return Err(self.error("leading zero in JSON number"));
                }
            }
            Some(b'1'..=b'9') => self.consume_digits(),
            _ => return Err(self.error("expected digits in JSON number")),
        }
        if self.consume_ascii(b'.') {
            if !self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                return Err(self.error("fraction requires at least one digit"));
            }
            self.consume_digits();
        }
        if self
            .peek_byte()
            .is_some_and(|byte| matches!(byte, b'e' | b'E'))
        {
            let _ = self.take_char();
            if self
                .peek_byte()
                .is_some_and(|byte| matches!(byte, b'+' | b'-'))
            {
                let _ = self.take_char();
            }
            if !self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
                return Err(self.error("exponent requires at least one digit"));
            }
            self.consume_digits();
        }
        Ok(())
    }

    /// Consumes a non-empty run of decimal digits.
    fn consume_digits(&mut self) {
        while self.peek_byte().is_some_and(|byte| byte.is_ascii_digit()) {
            let _ = self.take_char();
        }
    }

    /// Skips JSON whitespace and both supported JSONC comment forms.
    fn skip_trivia(&mut self) -> Result<(), ThemeParseError> {
        loop {
            while self.peek_char().is_some_and(char::is_whitespace) {
                let _ = self.take_char();
            }
            if self.peek_byte() != Some(b'/') {
                return Ok(());
            }
            match (self.byte_at(1), self.byte_at(1).is_some()) {
                (Some(b'/'), true) => self.skip_line_comment(),
                (Some(b'*'), true) => self.skip_block_comment()?,
                _ => return Ok(()),
            }
        }
    }

    /// Skips a line comment up to, but not including, its line terminator.
    fn skip_line_comment(&mut self) {
        self.consume_ascii(b'/');
        self.consume_ascii(b'/');
        while self
            .peek_char()
            .is_some_and(|character| character != '\n' && character != '\r')
        {
            let _ = self.take_char();
        }
    }

    /// Skips a block comment and reports an unterminated comment at its opening position.
    fn skip_block_comment(&mut self) -> Result<(), ThemeParseError> {
        let line = self.line;
        let column = self.column;
        self.consume_ascii(b'/');
        self.consume_ascii(b'*');
        while !self.is_eof() {
            if self.peek_byte() == Some(b'*') && self.byte_at(1) == Some(b'/') {
                self.consume_ascii(b'*');
                self.consume_ascii(b'/');
                return Ok(());
            }
            let _ = self.take_char();
        }
        Err(ThemeParseError::new(
            "unterminated block comment",
            line,
            column,
        ))
    }

    /// Matches a fixed JSON keyword at the current cursor.
    fn parse_literal(&mut self, literal: &str) -> Result<(), ThemeParseError> {
        if self.source.get(self.offset..self.offset + literal.len()) != Some(literal) {
            return Err(self.error("invalid JSON keyword"));
        }
        for _ in literal.bytes() {
            let _ = self.take_char();
        }
        Ok(())
    }

    /// Requires and consumes one ASCII syntax character.
    fn expect_ascii(&mut self, expected: u8, message: &str) -> Result<(), ThemeParseError> {
        if self.consume_ascii(expected) {
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    /// Consumes an ASCII byte only when it matches the current source byte.
    fn consume_ascii(&mut self, expected: u8) -> bool {
        if self.peek_byte() == Some(expected) {
            let _ = self.take_char();
            true
        } else {
            false
        }
    }

    /// Returns the current Unicode scalar without changing the cursor.
    fn peek_char(&self) -> Option<char> {
        self.source.get(self.offset..)?.chars().next()
    }

    /// Returns the current source byte without changing the cursor.
    fn peek_byte(&self) -> Option<u8> {
        self.source.as_bytes().get(self.offset).copied()
    }

    /// Reads one byte at a small positive offset without indexing past the input.
    fn byte_at(&self, offset: usize) -> Option<u8> {
        self.offset
            .checked_add(offset)
            .and_then(|index| self.source.as_bytes().get(index))
            .copied()
    }

    /// Advances by one Unicode scalar and maintains 1-based CR/LF-aware source coordinates.
    fn take_char(&mut self) -> Option<char> {
        let character = self.peek_char()?;
        self.offset += character.len_utf8();
        match character {
            '\r' => {
                self.line += 1;
                self.column = 1;
                self.last_was_cr = true;
            }
            '\n' => {
                if !self.last_was_cr {
                    self.line += 1;
                }
                self.column = 1;
                self.last_was_cr = false;
            }
            _ => {
                self.column += 1;
                self.last_was_cr = false;
            }
        }
        Some(character)
    }

    /// Reports whether the source cursor has reached the UTF-8 end boundary.
    fn is_eof(&self) -> bool {
        self.offset >= self.source.len()
    }

    /// Captures a parser error at the current 1-based source position.
    fn error(&self, message: &str) -> ThemeParseError {
        ThemeParseError::new(message, self.line, self.column)
    }
}
