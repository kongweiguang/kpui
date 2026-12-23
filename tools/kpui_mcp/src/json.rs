// @author kongweiguang

//! Dependency-free JSON parser and formatter for MCP's line-delimited messages.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Self>),
    Object(BTreeMap<String, Self>),
}

impl Value {
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.get(key),
            _ => None,
        }
    }
    pub(crate) fn string(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }
    pub(crate) fn unsigned(&self) -> Option<u64> {
        match self {
            Self::Number(value) => value.parse().ok(),
            _ => None,
        }
    }
}

/// Parses exactly one complete JSON value and rejects duplicate keys and malformed escapes.
pub(crate) fn parse(input: &str) -> Result<Value, String> {
    let mut parser = Parser { input, offset: 0 };
    parser.space();
    let value = parser.value(0)?;
    parser.space();
    if parser.offset == input.len() {
        Ok(value)
    } else {
        Err("trailing JSON bytes".to_owned())
    }
}

/// Formats one JSON value while preserving valid number tokens.
pub(crate) fn stringify(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.clone(),
        Value::String(value) => quote(value),
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(stringify).collect::<Vec<_>>().join(",")
        ),
        Value::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, item)| format!("{}:{}", quote(key), stringify(item)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// Quotes a string using the complete JSON control-character escape set.
pub(crate) fn quote(value: &str) -> String {
    let mut output = String::with_capacity(value.len().saturating_add(2));
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000c}' => output.push_str("\\f"),
            control if control < '\u{0020}' => {
                output.push_str(&format!("\\u{:04x}", control as u32));
            }
            ordinary => output.push(ordinary),
        }
    }
    output.push('"');
    output
}

struct Parser<'a> {
    input: &'a str,
    offset: usize,
}

impl Parser<'_> {
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 64 {
            return Err("JSON nesting exceeds 64 levels".to_owned());
        }
        self.space();
        match self.peek() {
            Some(b'n') => self.literal(b"null", Value::Null),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'"') => self.string().map(Value::String),
            Some(b'[') => self.array(depth + 1),
            Some(b'{') => self.object(depth + 1),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err("expected JSON value".to_owned()),
        }
    }

    fn literal(&mut self, bytes: &[u8], value: Value) -> Result<Value, String> {
        let end = self.offset.saturating_add(bytes.len());
        if self.input.as_bytes().get(self.offset..end) == Some(bytes) {
            self.offset = end;
            Ok(value)
        } else {
            Err("invalid JSON literal".to_owned())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut output = String::new();
        loop {
            match self
                .peek()
                .ok_or_else(|| "unterminated JSON string".to_owned())?
            {
                b'"' => {
                    self.offset += 1;
                    return Ok(output);
                }
                b'\\' => {
                    self.offset += 1;
                    self.escape(&mut output)?;
                }
                0..=0x1f => return Err("unescaped JSON control byte".to_owned()),
                _ => {
                    let character = self.input[self.offset..]
                        .chars()
                        .next()
                        .ok_or_else(|| "invalid string encoding".to_owned())?;
                    output.push(character);
                    self.offset += character.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, output: &mut String) -> Result<(), String> {
        let byte = self
            .peek()
            .ok_or_else(|| "incomplete JSON escape".to_owned())?;
        self.offset += 1;
        match byte {
            b'"' => output.push('"'),
            b'\\' => output.push('\\'),
            b'/' => output.push('/'),
            b'b' => output.push('\u{0008}'),
            b'f' => output.push('\u{000c}'),
            b'n' => output.push('\n'),
            b'r' => output.push('\r'),
            b't' => output.push('\t'),
            b'u' => {
                let high = self.hex_quad()?;
                let scalar = if (0xd800..=0xdbff).contains(&high) {
                    self.expect(b'\\')?;
                    self.expect(b'u')?;
                    let low = self.hex_quad()?;
                    if !(0xdc00..=0xdfff).contains(&low) {
                        return Err("invalid low surrogate".to_owned());
                    }
                    0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(low) - 0xdc00)
                } else if (0xdc00..=0xdfff).contains(&high) {
                    return Err("unpaired low surrogate".to_owned());
                } else {
                    u32::from(high)
                };
                output.push(
                    char::from_u32(scalar).ok_or_else(|| "invalid Unicode scalar".to_owned())?,
                );
            }
            _ => return Err("unknown JSON escape".to_owned()),
        }
        Ok(())
    }

    fn hex_quad(&mut self) -> Result<u16, String> {
        let mut value = 0_u16;
        for _ in 0..4 {
            let byte = self
                .peek()
                .ok_or_else(|| "short Unicode escape".to_owned())?;
            self.offset += 1;
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return Err("invalid Unicode escape".to_owned()),
            };
            value = (value << 4) | u16::from(digit);
        }
        Ok(value)
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.offset += 1;
        self.space();
        let mut values = Vec::new();
        if self.consume(b']') {
            return Ok(Value::Array(values));
        }
        loop {
            values.push(self.value(depth)?);
            self.space();
            if self.consume(b']') {
                return Ok(Value::Array(values));
            }
            self.expect(b',')?;
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        self.offset += 1;
        self.space();
        let mut fields = BTreeMap::new();
        if self.consume(b'}') {
            return Ok(Value::Object(fields));
        }
        loop {
            self.space();
            if self.peek() != Some(b'"') {
                return Err("expected JSON object key".to_owned());
            }
            let key = self.string()?;
            self.space();
            self.expect(b':')?;
            let value = self.value(depth)?;
            if fields.insert(key, value).is_some() {
                return Err("duplicate JSON object key".to_owned());
            }
            self.space();
            if self.consume(b'}') {
                return Ok(Value::Object(fields));
            }
            self.expect(b',')?;
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.offset;
        self.consume(b'-');
        match self.peek() {
            Some(b'0') => {
                self.offset += 1;
                if self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                    return Err("leading zero in JSON number".to_owned());
                }
            }
            Some(b'1'..=b'9') => self.digits(),
            _ => return Err("invalid JSON number".to_owned()),
        }
        if self.consume(b'.') {
            let before = self.offset;
            self.digits();
            if before == self.offset {
                return Err("missing fraction digits".to_owned());
            }
        }
        if self.consume(b'e') || self.consume(b'E') {
            if !self.consume(b'+') {
                self.consume(b'-');
            }
            let before = self.offset;
            self.digits();
            if before == self.offset {
                return Err("missing exponent digits".to_owned());
            }
        }
        Ok(Value::Number(self.input[start..self.offset].to_owned()))
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.offset += 1;
        }
    }
    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.consume(byte) {
            Ok(())
        } else {
            Err(format!("expected JSON byte {:?}", char::from(byte)))
        }
    }
    fn consume(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.offset += 1;
            true
        } else {
            false
        }
    }
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.offset).copied()
    }
    fn space(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| matches!(byte, b' ' | b'\r' | b'\n' | b'\t'))
        {
            self.offset += 1;
        }
    }
}
