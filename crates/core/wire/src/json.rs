//! Compact RFC 8259 borrowed-DOM JSON parser.
//!
//! Unescaped strings borrow directly from the input slice (`Cow::Borrowed`),
//! objects preserve document order in a `Vec`, and floating-point numbers use
//! an exact <=15-digit fast path before falling back to `str::parse::<f64>()`
//! (or JS `parseFloat` on `wasm32` with the `js` feature, avoiding linking
//! `core::num::dec2flt`'s lookup tables).

use std::borrow::Cow;

const MAX_DEPTH: usize = 127;

/// A JSON number, preserving unsigned and signed 64-bit integers separately
/// from floating-point numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    PosInt(u64),
    NegInt(i64),
    Float(f64),
}

impl Number {
    #[must_use]
    pub fn as_u64(self) -> Option<u64> {
        match self {
            Self::PosInt(v) => Some(v),
            Self::NegInt(_) | Self::Float(_) => None,
        }
    }

    #[must_use]
    pub fn as_i64(self) -> Option<i64> {
        match self {
            Self::PosInt(v) => i64::try_from(v).ok(),
            Self::NegInt(v) => Some(v),
            Self::Float(_) => None,
        }
    }

    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self {
            Self::PosInt(v) => v as f64,
            Self::NegInt(v) => v as f64,
            Self::Float(v) => v,
        }
    }
}

/// A JSON object stored as `(key, value)` pairs in document order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object<'a>(pub Vec<(Cow<'a, str>, Value<'a>)>);

impl<'a> Object<'a> {
    #[must_use]
    pub fn as_vec(&self) -> &[(Cow<'a, str>, Value<'a>)] {
        &self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the last member with `key` (matching `JSON.parse` / `serde_json`
    /// duplicate-key semantics).
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value<'a>> {
        self.0.iter().rev().find(|(k, _)| k.as_ref() == key).map(|(_, v)| v)
    }
}

/// A borrowed JSON value tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value<'a> {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    Str(Cow<'a, str>),
    Array(Vec<Value<'a>>),
    Object(Object<'a>),
}

impl<'a> Value<'a> {
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    #[must_use]
    pub fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }

    #[must_use]
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    #[must_use]
    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Number(n) => n.as_u64(),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Number(n) => n.as_i64(),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Number(n) => Some(n.as_f64()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_ref()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[Value<'a>]> {
        match self {
            Self::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_object(&self) -> Option<&Object<'a>> {
        match self {
            Self::Object(o) => Some(o),
            _ => None,
        }
    }
}

/// Parses an RFC 8259 JSON document into a borrowed [`Value`].
#[inline(never)]
pub fn parse(input: &str) -> Result<Value<'_>, String> {
    let mut scanner = Scanner::new(input);
    let value = scanner.parse_value()?;
    scanner.finish()?;
    Ok(value)
}

/// Streaming RFC 8259 JSON scanner that can decode typed structures directly
/// without allocating intermediate [`Value`] trees.
pub struct Scanner<'a> {
    parser: Parser<'a>,
}

impl<'a> Scanner<'a> {
    #[must_use]
    pub fn new(input: &'a str) -> Self {
        Self { parser: Parser { src: input, bytes: input.as_bytes(), pos: 0, depth: 0 } }
    }

    pub fn skip_ws(&mut self) {
        self.parser.skip_ws();
    }

    #[must_use]
    pub fn peek(&self) -> Option<u8> {
        self.parser.peek()
    }

    pub fn advance(&mut self) {
        self.parser.pos += 1;
    }

    #[cfg(target_family = "wasm")]
    #[must_use]
    #[inline]
    #[expect(clippy::unused_self, reason = "wasm omits source position")]
    pub fn error(&self, _msg: &'static str) -> String {
        invalid_json()
    }

    #[cfg(not(target_family = "wasm"))]
    #[must_use]
    pub fn error(&self, msg: &'static str) -> String {
        error_at(self.parser.src, self.parser.pos, msg)
    }

    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "wasm omits source position"))]
    fn finish_err(&self, err: ParseErr) -> String {
        #[cfg(target_family = "wasm")]
        {
            let ParseErr = err;
            invalid_json()
        }
        #[cfg(not(target_family = "wasm"))]
        error_at(self.parser.src, self.parser.pos, err)
    }

    pub fn expect(&mut self, expected: u8) -> Result<(), String> {
        self.parser.skip_ws();
        if self.parser.peek() == Some(expected) {
            self.parser.pos += 1;
            Ok(())
        } else {
            Err(self.error("expected token"))
        }
    }

    pub fn finish(&mut self) -> Result<(), String> {
        self.parser.skip_ws();
        if self.parser.pos != self.parser.bytes.len() {
            return Err(self.error("trailing characters"));
        }
        Ok(())
    }

    pub fn enter_container(&mut self) -> Result<(), String> {
        self.parser.depth += 1;
        if self.parser.depth > MAX_DEPTH {
            return Err(self.error("recursion limit exceeded"));
        }
        Ok(())
    }

    pub fn exit_container(&mut self) {
        self.parser.depth -= 1;
    }

    pub fn parse_null(&mut self) -> Result<(), String> {
        self.parser.skip_ws();
        self.parser.consume_literal(b"null").map_err(|msg| self.finish_err(msg))
    }

    pub fn parse_string(&mut self) -> Result<Cow<'a, str>, String> {
        self.parser.skip_ws();
        if self.parser.peek() != Some(b'"') {
            return Err(self.error("expected string"));
        }
        self.parser.parse_string().map_err(|msg| self.finish_err(msg))
    }

    pub fn parse_number(&mut self) -> Result<Number, String> {
        self.parser.skip_ws();
        self.parser.parse_number().map_err(|msg| self.finish_err(msg))
    }

    pub fn parse_f64(&mut self) -> Result<f64, String> {
        self.parser.skip_ws();
        self.parser.parse_f64().map_err(|msg| self.finish_err(msg))
    }

    pub fn parse_value(&mut self) -> Result<Value<'a>, String> {
        self.parser.parse_value().map_err(|msg| self.finish_err(msg))
    }
}

#[cfg(target_family = "wasm")]
#[derive(Clone, Copy)]
struct ParseErr;
#[cfg(not(target_family = "wasm"))]
type ParseErr = &'static str;

#[cfg(target_family = "wasm")]
const fn perr(_msg: &'static str) -> ParseErr {
    ParseErr
}

#[cfg(not(target_family = "wasm"))]
const fn perr(msg: &'static str) -> ParseErr {
    msg
}

#[cfg(target_family = "wasm")]
#[cold]
#[inline(never)]
fn invalid_json() -> String {
    "invalid JSON".to_owned()
}

#[cfg(not(target_family = "wasm"))]
#[inline(never)]
fn error_at(src: &str, pos: usize, msg: &'static str) -> String {
    let prefix = &src.as_bytes()[..pos.min(src.len())];
    let mut line = 1usize;
    let mut col = 1usize;
    for &b in prefix {
        if b == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    format!("{msg} at line {line} column {col}")
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn consume_literal(&mut self, lit: &[u8]) -> Result<(), ParseErr> {
        if self.bytes.get(self.pos..).is_some_and(|rest| rest.starts_with(lit)) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(perr("expected literal"))
        }
    }

    fn parse_value(&mut self) -> Result<Value<'a>, ParseErr> {
        self.skip_ws();
        let b = self.peek().ok_or(perr("EOF while parsing a value"))?;
        match b {
            b'n' => {
                self.consume_literal(b"null")?;
                Ok(Value::Null)
            }
            b't' => {
                self.consume_literal(b"true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.consume_literal(b"false")?;
                Ok(Value::Bool(false))
            }
            b'"' => Ok(Value::Str(self.parse_string()?)),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => Ok(Value::Number(self.parse_number()?)),
            _ => Err(perr("expected value")),
        }
    }

    fn enter_container(&mut self, close: u8) -> Result<bool, ParseErr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(perr("recursion limit exceeded"));
        }
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(close) {
            self.pos += 1;
            self.depth -= 1;
            return Ok(false);
        }
        Ok(true)
    }

    fn next_container_item(&mut self, close: u8) -> Result<bool, ParseErr> {
        self.skip_ws();
        match self.peek() {
            Some(b',') => {
                self.pos += 1;
                Ok(true)
            }
            Some(b) if b == close => {
                self.pos += 1;
                self.depth -= 1;
                Ok(false)
            }
            _ => Err(perr("expected `,` or closing delimiter")),
        }
    }

    fn parse_array(&mut self) -> Result<Value<'a>, ParseErr> {
        let mut items = Vec::new();
        if self.enter_container(b']')? {
            loop {
                items.push(self.parse_value()?);
                if !self.next_container_item(b']')? {
                    break;
                }
            }
        }
        Ok(Value::Array(items))
    }

    fn parse_object(&mut self) -> Result<Value<'a>, ParseErr> {
        let mut members = Vec::new();
        if self.enter_container(b'}')? {
            loop {
                self.skip_ws();
                if self.peek() != Some(b'"') {
                    return Err(perr("key must be a string"));
                }
                let key = self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(perr("expected `:`"));
                }
                self.pos += 1;
                let value = self.parse_value()?;
                members.push((key, value));
                if !self.next_container_item(b'}')? {
                    break;
                }
            }
        }
        Ok(Value::Object(Object(members)))
    }

    fn parse_string(&mut self) -> Result<Cow<'a, str>, ParseErr> {
        self.pos += 1; // opening '"'
        let start = self.pos;
        let mut owned: Option<String> = None;
        let mut chunk_start = start;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'"' => {
                    let end = self.pos;
                    self.pos += 1;
                    return Ok(match owned {
                        None => Cow::Borrowed(&self.src[start..end]),
                        Some(mut buf) => {
                            if chunk_start < end {
                                buf.push_str(&self.src[chunk_start..end]);
                            }
                            Cow::Owned(buf)
                        }
                    });
                }
                b'\\' => {
                    let buf = owned.get_or_insert_with(String::new);
                    if chunk_start < self.pos {
                        buf.push_str(&self.src[chunk_start..self.pos]);
                    }
                    self.pos += 1;
                    let esc = self.peek().ok_or(perr("EOF while parsing a string"))?;
                    self.pos += 1;
                    let ch = match esc {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{0008}',
                        b'f' => '\u{000C}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err(perr("lone leading surrogate in hex escape"));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(perr("unexpected end of hex escape"));
                                }
                                let combined = 0x10000 + ((u32::from(code) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                                char::from_u32(combined).ok_or(perr("invalid unicode code point"))?
                            } else {
                                char::from_u32(u32::from(code)).ok_or(perr("lone trailing surrogate in hex escape"))?
                            }
                        }
                        _ => return Err(perr("invalid escape")),
                    };
                    buf.push(ch);
                    chunk_start = self.pos;
                }
                0x00..=0x1F => return Err(perr("control character found in string")),
                _ => self.pos += 1,
            }
        }
        Err(perr("EOF while parsing a string"))
    }

    fn parse_hex4(&mut self) -> Result<u16, ParseErr> {
        let mut val = 0u16;
        for _ in 0..4 {
            let b = self.peek().ok_or(perr("EOF while parsing a string"))?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a') + 10,
                b'A'..=b'F' => u16::from(b - b'A') + 10,
                _ => return Err(perr("invalid hex escape")),
            };
            val = (val << 4) | digit;
            self.pos += 1;
        }
        Ok(val)
    }

    fn parse_f64(&mut self) -> Result<f64, ParseErr> {
        let scanned = self.scan_number()?;
        finish_f64(&self.src[scanned.start..scanned.end], &scanned)
    }

    fn parse_number(&mut self) -> Result<Number, ParseErr> {
        let scanned = self.scan_number()?;
        if !scanned.is_float && !scanned.int_overflow {
            if !scanned.negative {
                return Ok(Number::PosInt(scanned.mantissa));
            }
            if scanned.mantissa == 0 {
                return Ok(Number::Float(-0.0));
            }
            if let Ok(v) = i64::try_from(scanned.mantissa) {
                return Ok(Number::NegInt(-v));
            }
            if scanned.mantissa == (i64::MAX as u64) + 1 {
                return Ok(Number::NegInt(i64::MIN));
            }
        }
        Ok(Number::Float(finish_f64(&self.src[scanned.start..scanned.end], &scanned)?))
    }

    fn scan_number(&mut self) -> Result<ScannedNumber, ParseErr> {
        let start = self.pos;
        let bytes = self.bytes;
        let mut p = self.pos;
        let negative = bytes.get(p) == Some(&b'-');
        if negative {
            p += 1;
        }
        let mut mantissa = 0u64;
        let mut digits = 0usize;
        let mut int_overflow = false;
        match bytes.get(p).copied() {
            Some(b'0') => {
                p += 1;
            }
            Some(b @ b'1'..=b'9') => {
                mantissa = u64::from(b - b'0');
                digits = 1;
                p += 1;
                while let Some(&d @ b'0'..=b'9') = bytes.get(p) {
                    if !int_overflow {
                        match mantissa.checked_mul(10).and_then(|v| v.checked_add(u64::from(d - b'0'))) {
                            Some(v) => mantissa = v,
                            None => int_overflow = true,
                        }
                    }
                    digits += 1;
                    p += 1;
                }
            }
            _ => return Err(perr("invalid number")),
        }
        let mut frac_digits = 0usize;
        let mut is_float = false;
        if bytes.get(p) == Some(&b'.') {
            is_float = true;
            p += 1;
            let frac_start = p;
            while let Some(&d @ b'0'..=b'9') = bytes.get(p) {
                if digits < 16 {
                    mantissa = mantissa * 10 + u64::from(d - b'0');
                }
                digits += 1;
                frac_digits += 1;
                p += 1;
            }
            if p == frac_start {
                return Err(perr("invalid number"));
            }
        }
        let has_exp = matches!(bytes.get(p), Some(b'e' | b'E'));
        if has_exp {
            is_float = true;
            p += 1;
            if matches!(bytes.get(p), Some(b'+' | b'-')) {
                p += 1;
            }
            let exp_start = p;
            while matches!(bytes.get(p), Some(b'0'..=b'9')) {
                p += 1;
            }
            if p == exp_start {
                return Err(perr("invalid number"));
            }
        }
        self.pos = p;
        Ok(ScannedNumber { start, end: p, negative, mantissa, digits, frac_digits, has_exp, is_float, int_overflow })
    }
}

struct ScannedNumber {
    start: usize,
    end: usize,
    negative: bool,
    mantissa: u64,
    digits: usize,
    frac_digits: usize,
    has_exp: bool,
    is_float: bool,
    int_overflow: bool,
}

fn finish_f64(slice: &str, scanned: &ScannedNumber) -> Result<f64, ParseErr> {
    // Both `mantissa` (< 10^15 < 2^53) and `10^frac_digits` (<= 10^15 < 2^53)
    // are exact in IEEE 754 `f64`, so a single division is correctly rounded.
    if !scanned.has_exp && scanned.digits <= 15 && scanned.frac_digits <= 15 {
        let mut scale = 1.0f64;
        for _ in 0..scanned.frac_digits {
            scale *= 10.0;
        }
        let val = (scanned.mantissa as f64) / scale;
        return Ok(if scanned.negative { -val } else { val });
    }
    parse_validated_json_f64(slice)
}

#[inline(never)]
fn parse_validated_json_f64(slice: &str) -> Result<f64, ParseErr> {
    #[cfg(all(target_family = "wasm", feature = "js"))]
    let f = js_sys::parse_float(slice);
    #[cfg(not(all(target_family = "wasm", feature = "js")))]
    let f = slice.parse::<f64>().map_err(|_| perr("invalid number"))?;
    if !f.is_finite() {
        return Err(perr("number out of range"));
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_primitives_escapes_and_collections() {
        let v = parse(r#" {"a": null, "b": true, "c": false, "u": 42, "i": -7, "f": 1.25e2, "z": -0, "s": "hi\n\"\\\u0041\uD83D\uDE00", "arr": [1, "two"]} "#).unwrap();
        let obj = v.as_object().unwrap();
        assert!(obj.get("a").unwrap().is_null());
        assert_eq!(obj.get("b").unwrap().as_bool(), Some(true));
        assert_eq!(obj.get("c").unwrap().as_bool(), Some(false));
        assert_eq!(obj.get("u").unwrap().as_u64(), Some(42));
        assert_eq!(obj.get("i").unwrap().as_i64(), Some(-7));
        assert_eq!(obj.get("f").unwrap().as_f64(), Some(125.0));
        assert!(obj.get("z").unwrap().as_f64().unwrap().is_sign_negative());
        assert_eq!(obj.get("s").unwrap().as_str(), Some("hi\n\"\\A😀"));
        assert_eq!(obj.get("arr").unwrap().as_array().unwrap().len(), 2);
        // Unescaped strings borrow directly from the input.
        assert!(matches!(obj.get("arr").unwrap().as_array().unwrap()[1], Value::Str(Cow::Borrowed("two"))));
    }

    #[test]
    fn rejects_invalid_json_and_deep_nesting() {
        for bad in ["", "01", "-.5", "1.", "1e", "[1,]", "{\"a\":1,}", "\"\n\"", "\"\\uD800\"", "true false", "1e999"] {
            assert!(parse(bad).is_err(), "should reject {bad:?}");
        }
        let too_deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(parse(&too_deep).is_err());
        let ok_depth = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok_depth).is_ok());
    }
}
