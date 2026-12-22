//! JSON for the small records of the system: accounts, groups, settings and
//! services.
//!
//! The types derive the traits of `miniserde`. This module replaces only its
//! parser and its writer, for two reasons (decision 0391):
//!
//! - The parser of `miniserde` always contains the conversion to `f64`, which
//!   links a table and the software routines for double precision. No record
//!   has a field with a fraction.
//! - The depth of a record has a limit (Core #987), so a recursive parser
//!   needs a small and bounded stack and no heap layers.
//!
//! A type with an `f32` or `f64` field must not use this module.

use alloc::{borrow::Cow, string::String};
use core::fmt::Write;
use miniserde::{
    Deserialize, Error, Result, Serialize,
    de::Visitor,
    ser::{Fragment, Map, Seq},
};

/// The top-level object counts as one level. Group records and SNTP
/// configurations also contain a list. See Core #987.
pub const MAXIMUM_NESTING_DEPTH: usize = 2;

/// Parse a record.
///
/// Return an error when arrays and objects, also in unknown fields, are deeper
/// than [`MAXIMUM_NESTING_DEPTH`]. A number with a fraction or an exponent, or
/// a number outside the 64-bit integers, is accepted only in an unknown field.
pub fn from_str<T: Deserialize>(text: &str) -> Result<T> {
    let mut output = None;
    let mut parser = Parser { text, position: 0 };
    parser.parse_value(T::begin(&mut output), 0)?;
    if parser.peek_token().is_some() {
        return Err(Error);
    }
    output.ok_or(Error)
}

/// Write a record without spaces.
///
/// The nesting has no limit here. A floating-point value becomes `null`.
pub fn to_string<T: Serialize>(value: &T) -> String {
    let mut output = String::new();
    write_value(&mut output, value);
    output
}

struct Parser<'a> {
    text: &'a str,
    position: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.position).copied()
    }

    /// The next byte after the white space, without consuming it.
    fn peek_token(&mut self) -> Option<u8> {
        while let Some(b' ' | b'\n' | b'\t' | b'\r') = self.peek() {
            self.position += 1;
        }
        self.peek()
    }

    fn next(&mut self) -> Result<u8> {
        let byte = self.peek().ok_or(Error)?;
        self.position += 1;
        Ok(byte)
    }

    /// Consume `byte` after the white space.
    fn expect(&mut self, byte: u8) -> Result<()> {
        if self.peek_token() != Some(byte) {
            return Err(Error);
        }
        self.position += 1;
        Ok(())
    }

    fn parse_word(&mut self, word: &str) -> Result<()> {
        if !self.text.as_bytes()[self.position..].starts_with(word.as_bytes()) {
            return Err(Error);
        }
        self.position += word.len();
        Ok(())
    }

    /// `depth` is the number of open arrays and objects.
    fn parse_value(&mut self, visitor: &mut dyn Visitor, depth: usize) -> Result<()> {
        match self.peek_token().ok_or(Error)? {
            b'{' if depth < MAXIMUM_NESTING_DEPTH => {
                self.position += 1;
                let mut map = visitor.map()?;
                let mut first = true;
                while self.has_element(b'}', &mut first)? {
                    self.expect(b'"')?;
                    let key = self.parse_string()?;
                    self.expect(b':')?;
                    self.parse_value(map.key(&key)?, depth + 1)?;
                }
                map.finish()
            }
            b'[' if depth < MAXIMUM_NESTING_DEPTH => {
                self.position += 1;
                let mut sequence = visitor.seq()?;
                let mut first = true;
                while self.has_element(b']', &mut first)? {
                    self.parse_value(sequence.element()?, depth + 1)?;
                }
                sequence.finish()
            }
            b'"' => {
                self.position += 1;
                visitor.string(&self.parse_string()?)
            }
            b'n' => {
                self.parse_word("null")?;
                visitor.null()
            }
            b't' => {
                self.parse_word("true")?;
                visitor.boolean(true)
            }
            b'f' => {
                self.parse_word("false")?;
                visitor.boolean(false)
            }
            b'-' | b'0'..=b'9' => self.parse_number(visitor),
            _ => Err(Error),
        }
    }

    /// Consume the `close` byte, or the comma between two elements.
    fn has_element(&mut self, close: u8, first: &mut bool) -> Result<bool> {
        if self.peek_token() == Some(close) {
            self.position += 1;
            return Ok(false);
        }
        if !core::mem::take(first) {
            self.expect(b',')?;
        }
        Ok(true)
    }

    /// Consume the digits. Return whether there was one.
    fn skip_digits(&mut self) -> bool {
        let start = self.position;
        while let Some(b'0'..=b'9') = self.peek() {
            self.position += 1;
        }
        self.position > start
    }

    fn parse_number(&mut self, visitor: &mut dyn Visitor) -> Result<()> {
        let start = self.position;
        let negative = self.peek() == Some(b'-');
        if negative {
            self.position += 1;
        }
        let first_digit = self.peek();
        let digits = self.position;
        if !self.skip_digits() || (first_digit == Some(b'0') && self.position > digits + 1) {
            return Err(Error);
        }
        let integer = &self.text[start..self.position];
        let mut is_integer = true;
        if self.peek() == Some(b'.') {
            self.position += 1;
            is_integer = false;
            if !self.skip_digits() {
                return Err(Error);
            }
        }
        if let Some(b'e' | b'E') = self.peek() {
            self.position += 1;
            is_integer = false;
            if let Some(b'+' | b'-') = self.peek() {
                self.position += 1;
            }
            if !self.skip_digits() {
                return Err(Error);
            }
        }
        if is_integer {
            if negative {
                if let Ok(value) = integer.parse() {
                    return visitor.negative(value);
                }
            } else if let Ok(value) = integer.parse() {
                return visitor.nonnegative(value);
            }
        }
        // An unknown field ignores the value. An integer field refuses it.
        visitor.float(f64::NAN)
    }

    /// Parse a string after its opening quote.
    fn parse_string(&mut self) -> Result<Cow<'a, str>> {
        let mut output = Cow::Borrowed("");
        loop {
            let start = self.position;
            while !matches!(self.peek().ok_or(Error)?, b'"' | b'\\' | 0..=0x1F) {
                self.position += 1;
            }
            let part = &self.text[start..self.position];
            if output.is_empty() {
                output = Cow::Borrowed(part);
            } else {
                output.to_mut().push_str(part);
            }
            match self.next()? {
                b'"' => return Ok(output),
                b'\\' => {
                    let character = self.parse_escape()?;
                    output.to_mut().push(character);
                }
                _ => return Err(Error),
            }
        }
    }

    fn parse_escape(&mut self) -> Result<char> {
        Ok(match self.next()? {
            byte @ (b'"' | b'\\' | b'/') => byte.into(),
            b'b' => '\u{8}',
            b'f' => '\u{C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.parse_hexadecimal()?;
                // A character outside the basic plane has two escapes.
                let code = if (0xD800..0xDC00).contains(&first) {
                    self.parse_word("\\u")?;
                    let second = self.parse_hexadecimal()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err(Error);
                    }
                    0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                } else {
                    first
                };
                char::from_u32(code).ok_or(Error)?
            }
            _ => return Err(Error),
        })
    }

    fn parse_hexadecimal(&mut self) -> Result<u32> {
        let mut value = 0;
        for _ in 0..4 {
            let digit = char::from(self.next()?).to_digit(16).ok_or(Error)?;
            value = value * 16 + digit;
        }
        Ok(value)
    }
}

fn write_value(output: &mut String, value: &dyn Serialize) {
    // Writing to a string cannot fail.
    let _ = match value.begin() {
        Fragment::Null | Fragment::F64(_) => output.write_str("null"),
        Fragment::Bool(value) => output.write_str(if value { "true" } else { "false" }),
        Fragment::Str(text) => {
            write_text(output, &text);
            Ok(())
        }
        Fragment::U64(value) => write!(output, "{value}"),
        Fragment::I64(value) => write!(output, "{value}"),
        Fragment::Seq(mut sequence) => {
            write_sequence(output, &mut *sequence);
            Ok(())
        }
        Fragment::Map(mut map) => {
            write_map(output, &mut *map);
            Ok(())
        }
    };
}

fn write_sequence(output: &mut String, sequence: &mut dyn Seq) {
    let mut separator = '[';
    while let Some(element) = sequence.next() {
        output.push(separator);
        separator = ',';
        write_value(output, element);
    }
    if separator == '[' {
        output.push('[');
    }
    output.push(']');
}

fn write_map(output: &mut String, map: &mut dyn Map) {
    let mut separator = '{';
    while let Some((key, value)) = map.next() {
        output.push(separator);
        separator = ',';
        write_text(output, &key);
        output.push(':');
        write_value(output, value);
    }
    if separator == '{' {
        output.push('{');
    }
    output.push('}');
}

fn write_text(output: &mut String, text: &str) {
    output.push('"');
    for character in text.chars() {
        let escape = match character {
            '"' | '\\' => character,
            '\u{8}' => 'b',
            '\u{C}' => 'f',
            '\n' => 'n',
            '\r' => 'r',
            '\t' => 't',
            '\0'..='\u{1F}' => {
                let _ = write!(output, "\\u{:04x}", u32::from(character));
                continue;
            }
            _ => {
                output.push(character);
                continue;
            }
        };
        output.push('\\');
        output.push(escape);
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{string::ToString, vec, vec::Vec};

    #[derive(Debug, PartialEq, Deserialize, Serialize)]
    struct Record {
        unsigned: Option<u64>,
        signed: Option<i64>,
        byte: Option<u8>,
        flag: Option<bool>,
        text: Option<String>,
        list: Option<Vec<u16>>,
        names: Option<Vec<String>>,
    }

    const EMPTY: Record = Record {
        unsigned: None,
        signed: None,
        byte: None,
        flag: None,
        text: None,
        list: None,
        names: None,
    };

    /// The two parsers must accept the same records and read the same values.
    #[track_caller]
    fn check(text: &str) -> Option<Record> {
        let expected = miniserde::json::from_str::<Record>(text).ok();
        assert_eq!(from_str::<Record>(text).ok(), expected, "{text}");
        expected
    }

    #[test]
    fn reads_the_same_values_as_miniserde() {
        for value in [
            "0",
            "-0",
            "7",
            "-7",
            "255",
            "256",
            "-1",
            "007",
            "-",
            "+1",
            "1.5",
            "1.",
            ".5",
            "1e3",
            "1E+3",
            "1e-3",
            "1e",
            "1e+",
            "-1.5",
            "18446744073709551615",
            "18446744073709551616",
            "-9223372036854775808",
            "-9223372036854775809",
            "null",
            "nul",
            "nullx",
            "true",
            "false",
            "tru",
            "\"a\"",
            "[]",
            "[1]",
            "[1,2]",
            "[1,]",
            "[,1]",
            "[1 2]",
            "[1",
            "]",
            "[65535]",
            "[65536]",
            "[\"a\",\"b\"]",
            "[null]",
            "{}",
            "{\"a\":1}",
            "{\"a\":1,}",
            "{\"a\" 1}",
            "{a:1}",
            "",
            "\u{e9}",
        ] {
            for field in [
                "unsigned", "signed", "byte", "flag", "text", "list", "names", "other",
            ] {
                check(&alloc::format!("{{\"{field}\":{value}}}"));
                check(&alloc::format!(
                    " {{ \"{field}\" : {value} , \"byte\" : 3 }} "
                ));
            }
            check(value);
        }
        assert_eq!(check("{}"), Some(EMPTY));
        for text in [
            "{} {}",
            "{},",
            "{}\n",
            "\u{feff}{}",
            "{\"byte\":1,\"byte\":2}",
        ] {
            check(text);
        }
    }

    #[test]
    fn reads_the_same_strings_as_miniserde() {
        for text in [
            r"plain",
            r"\n\r\t\b\f\/\\\x",
            r"a\nb\tc",
            r#"\""#,
            r"\u0041",
            r"\u00e9\u00E9",
            r"\ud83d\ude00",
            r"\ud83d",
            r"\ud83d\n",
            r"\ud83dx",
            r"\ude00",
            r"\ud83d\u0041",
            r"\u12",
            r"\u12g4",
            r"\u+123",
            r"\",
            "\u{e9}\u{1f600}",
            "raw\nline",
            "\u{7f}",
            "\0",
        ] {
            check(&alloc::format!("{{\"text\":\"{text}\"}}"));
            check(&alloc::format!("{{\"{text}\":1}}"));
        }
        check("{\"text\":\"open");
        assert_eq!(
            check(r#"{"te\u0078t":"\ud83d\ude00 a\\"}"#).unwrap().text,
            Some("\u{1f600} a\\".to_string())
        );
    }

    #[test]
    fn writes_the_same_text_as_miniserde() {
        let every_ascii: String = (0..=127_u8).map(char::from).collect();
        for record in [
            EMPTY,
            Record {
                unsigned: Some(u64::MAX),
                signed: Some(i64::MIN),
                byte: Some(0),
                flag: Some(true),
                text: Some(every_ascii + "\u{e9}\u{1f600}"),
                list: Some(vec![]),
                names: Some(vec!["a".to_string(), "\"".to_string()]),
            },
            Record {
                list: Some(vec![1, 65535]),
                flag: Some(false),
                ..EMPTY
            },
        ] {
            let text = to_string(&record);
            assert_eq!(text, miniserde::json::to_string(&record));
            assert_eq!(from_str::<Record>(&text).unwrap(), record);
        }
    }

    #[test]
    fn limits_the_depth_of_arrays_and_objects() {
        assert!(from_str::<Record>(r#"{"list":[],"object":{}}"#).is_ok());
        assert!(from_str::<Record>(r#"{"array":[{}]}"#).is_err());
        assert!(from_str::<Record>(r#"{"object":{"array":[]}}"#).is_err());
        assert!(from_str::<Record>(r#"{"other":["\"{{[","ends with \\"],"object":{}}"#).is_ok());
        assert!(from_str::<Record>(r#"{"text":"ends with \\","array":[[]]}"#).is_err());
        assert!(from_str::<Record>(&"[".repeat(4096)).is_err());
    }
}
