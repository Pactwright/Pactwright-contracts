//! Canonical-JSON parity cases for `condition_hash`.
//!
//! `test-vectors/condition_hash.json` is produced by the Kit's canonical JSON
//! (`Witness conditionHash()`): object keys sorted at every level, array order
//! preserved, no insignificant whitespace, only the standard JSON escapes, and
//! literal UTF-8 for non-ASCII text. The contract treats `condition_hash` as
//! opaque bytes, so this suite pins the canonicalization contract in Rust and
//! checks every committed case and the tricky edge cases against it.

use super::std::{
    format, fs,
    path::Path,
    string::{String, ToString},
    vec::Vec,
};
use soroban_sdk::{Bytes, Env};

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn parse(text: &str) -> Result<Json, String> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            pos: 0,
        };
        parser.skip_ws();
        let value = parser.value()?;
        parser.skip_ws();
        if parser.pos != parser.bytes.len() {
            return Err(format!("trailing characters at byte {}", parser.pos));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(actual) if actual == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(actual) => Err(format!(
                "expected `{}` at byte {}, found 0x{actual:02x}",
                expected as char, self.pos
            )),
            None => Err(format!("expected `{}` at end of input", expected as char)),
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            None => Err("unexpected end of input".to_string()),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(other) => Err(format!(
                "unexpected byte 0x{other:02x} at byte {}",
                self.pos
            )),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, String> {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key string at byte {}", self.pos));
            }
            let key = self.string()?;
            if entries.iter().any(|(existing, _)| *existing == key) {
                return Err(format!("duplicate key `{key}`"));
            }
            self.skip_ws();
            self.expect(b':')?;
            let value = self.value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(format!(
                        "expected `,` or `}}` at byte {}, found 0x{other:02x}",
                        self.pos
                    ))
                }
                None => return Err("unterminated object".to_string()),
            }
        }
        Ok(Json::Object(entries))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(format!(
                        "expected `,` or `]` at byte {}, found 0x{other:02x}",
                        self.pos
                    ))
                }
                None => return Err("unterminated array".to_string()),
            }
        }
        Ok(Json::Array(items))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| "unterminated string".to_string())?;
            self.pos += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escape = self
                        .peek()
                        .ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let scalar = if (0xD800..=0xDBFF).contains(&first) {
                                if self.peek() != Some(b'\\') {
                                    return Err("unpaired high surrogate".to_string());
                                }
                                self.pos += 1;
                                if self.peek() != Some(b'u') {
                                    return Err("unpaired high surrogate".to_string());
                                }
                                self.pos += 1;
                                let second = self.hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return Err("invalid low surrogate".to_string());
                                }
                                0x10000
                                    + ((u32::from(first) - 0xD800) << 10)
                                    + (u32::from(second) - 0xDC00)
                            } else if (0xDC00..=0xDFFF).contains(&first) {
                                return Err("unpaired low surrogate".to_string());
                            } else {
                                u32::from(first)
                            };
                            let ch = char::from_u32(scalar)
                                .ok_or_else(|| "invalid unicode scalar".to_string())?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        other => {
                            return Err(format!(
                                "invalid escape `\\{}` at byte {}",
                                other as char,
                                self.pos - 1
                            ))
                        }
                    }
                }
                b if b < 0x20 => {
                    return Err(format!("unescaped control character 0x{b:02x} in string"))
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| "invalid UTF-8 in string".to_string())
    }

    fn hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\u escape".to_string());
        }
        let mut value = 0u16;
        for _ in 0..4 {
            let byte = self.bytes[self.pos];
            self.pos += 1;
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => {
                    return Err(format!(
                        "invalid hex digit in \\u escape at byte {}",
                        self.pos - 1
                    ))
                }
            };
            value = (value << 4) | u16::from(digit);
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(format!("leading zero in number at byte {start}"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at byte {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("fraction without digits".to_string());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("exponent without digits".to_string());
            }
        }
        let text = core::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        Ok(Json::Number(text.to_string()))
    }
}

fn escape_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_canonical(value: &Json, out: &mut String) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(number) => out.push_str(number),
        Json::String(text) => escape_string(text, out),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Json::Object(entries) => {
            // Sorted by UTF-8 bytes (equivalent to code point order); for the
            // BMP keys tested here this matches UTF-16 code unit order too.
            let mut sorted: Vec<&(String, Json)> = entries.iter().collect();
            sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            out.push('{');
            for (index, (key, item)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                escape_string(key, out);
                out.push(':');
                write_canonical(item, out);
            }
            out.push('}');
        }
    }
}

fn canonicalize(value: &Json) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn sha256_hex(text: &str) -> String {
    let env = Env::default();
    let digest = env
        .crypto()
        .sha256(&Bytes::from_slice(&env, text.as_bytes()))
        .to_array();
    let mut out = String::new();
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn verify_case(condition: &Json, canonical: &str, output: &str) -> Result<(), String> {
    let computed = canonicalize(condition);
    if computed != canonical {
        return Err(format!(
            "canonical drift: expected {canonical}, computed {computed}"
        ));
    }
    let digest = sha256_hex(canonical);
    if digest != output {
        return Err(format!(
            "digest drift: expected {output}, computed {digest}"
        ));
    }
    Ok(())
}

fn canonical_json(text: &str) -> String {
    canonicalize(&Parser::parse(text).unwrap())
}

#[test]
fn committed_condition_vectors_match_canonical_json() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors/condition_hash.json");
    let text = fs::read_to_string(&path).unwrap();
    let root = Parser::parse(&text).unwrap();
    let cases = root.get("cases").and_then(Json::as_array).unwrap();
    assert!(cases.len() >= 3, "condition_hash.json needs all cases");
    for case in cases {
        let name = case.get("name").and_then(Json::as_str).unwrap();
        let condition = case
            .get("input")
            .and_then(|input| input.get("condition"))
            .unwrap_or_else(|| panic!("case {name}: missing input.condition"));
        let canonical = case
            .get("canonical")
            .and_then(Json::as_str)
            .unwrap_or_else(|| panic!("case {name}: missing canonical"));
        let output = case
            .get("output")
            .and_then(Json::as_str)
            .unwrap_or_else(|| panic!("case {name}: missing output"));
        verify_case(condition, canonical, output)
            .unwrap_or_else(|err| panic!("case `{name}`: {err}"));
    }
}

#[test]
fn nested_objects_sort_keys_at_every_level() {
    let input = r#"{"z":{"b":1,"a":2},"a":[{"d":true,"c":null},{"y":1,"x":2}]}"#;
    let expected = r#"{"a":[{"c":null,"d":true},{"x":2,"y":1}],"z":{"a":2,"b":1}}"#;
    assert_eq!(canonical_json(input), expected);
    assert_eq!(canonical_json(input), canonical_json(expected));
    assert_eq!(sha256_hex(&canonical_json(input)), sha256_hex(expected));
}

#[test]
fn arrays_of_objects_preserve_array_order_and_sort_each_object() {
    let first = r#"[{"b":1,"a":2},{"d":4,"c":3}]"#;
    let first_reordered_keys = r#"[{"a":2,"b":1},{"c":3,"d":4}]"#;
    let reversed = r#"[{"d":4,"c":3},{"b":1,"a":2}]"#;
    assert_eq!(canonical_json(first), r#"[{"a":2,"b":1},{"c":3,"d":4}]"#);
    assert_eq!(canonical_json(first), canonical_json(first_reordered_keys));
    assert_ne!(canonical_json(first), canonical_json(reversed));
    assert_ne!(
        sha256_hex(&canonical_json(first)),
        sha256_hex(&canonical_json(reversed))
    );
}

#[test]
fn booleans_nulls_numbers_and_deep_nesting() {
    let depth = 32;
    let mut input = String::from(r#"{"z":true,"a":null,"m":-42,"n":0}"#);
    let mut expected = String::from(r#"{"a":null,"m":-42,"n":0,"z":true}"#);
    for _ in 0..depth {
        input = format!("{{\"k\":{input}}}");
        expected = format!("{{\"k\":{expected}}}");
    }
    let canonical = canonical_json(&input);
    assert_eq!(canonical, expected);
    let digest = sha256_hex(&canonical);
    assert_eq!(digest.len(), 64);
    assert!(digest
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    // Changing a boolean changes the digest; changing only whitespace does not.
    let changed = input.replace("true", "false");
    assert_ne!(sha256_hex(&canonical_json(&changed)), digest);
    let spaced = input.replace("\"z\"", "  \"z\"  ");
    assert_eq!(canonical_json(&spaced), canonical);
}

#[test]
fn escaped_quotes_backslashes_and_control_characters() {
    let input =
        r#"{"path":"C:\\temp\\file","quote":"say \"hi\"","both":"\"\\","tab":"a\tb","nl":"a\nb"}"#;
    let expected =
        r#"{"both":"\"\\","nl":"a\nb","path":"C:\\temp\\file","quote":"say \"hi\"","tab":"a\tb"}"#;
    assert_eq!(canonical_json(input), expected);
    let reordered =
        r#"{"nl":"a\nb","tab":"a\tb","quote":"say \"hi\"","path":"C:\\temp\\file","both":"\"\\"}"#;
    assert_eq!(canonical_json(input), canonical_json(reordered));
    assert_eq!(sha256_hex(&canonical_json(input)), sha256_hex(expected));
}

#[test]
fn empty_object_and_empty_array_hash_differently() {
    let object = canonical_json("{}");
    let array = canonical_json("[]");
    assert_eq!(object, "{}");
    assert_eq!(array, "[]");
    assert_ne!(object, array);
    assert_ne!(sha256_hex(&object), sha256_hex(&array));
    assert_eq!(sha256_hex("{}"), sha256_hex(&object));
    assert_eq!(sha256_hex("[]"), sha256_hex(&array));

    let nested_object = canonical_json(r#"{"a":{}}"#);
    let nested_array = canonical_json(r#"{"a":[]}"#);
    assert_ne!(nested_object, nested_array);
    assert_ne!(sha256_hex(&nested_object), sha256_hex(&nested_array));
}

#[test]
fn unicode_keys_sort_in_code_unit_order() {
    let input = r#"{"é":"accent","a":"ascii","Z":"upper","€":"euro","日本":"jp","z":"lower"}"#;
    let expected = r#"{"Z":"upper","a":"ascii","z":"lower","é":"accent","€":"euro","日本":"jp"}"#;
    assert_eq!(canonical_json(input), expected);
    let reversed = r#"{"日本":"jp","€":"euro","é":"accent","z":"lower","a":"ascii","Z":"upper"}"#;
    assert_eq!(canonical_json(input), canonical_json(reversed));
    assert_eq!(sha256_hex(&canonical_json(input)), sha256_hex(expected));
    // A different Unicode key is a different condition hash.
    let other = input.replace("\"jp\"", "\"日本\"");
    assert_ne!(sha256_hex(&canonical_json(&other)), sha256_hex(expected));
}

#[test]
fn negative_inputs_fail_closed() {
    for bad in [
        r#"{"a":}"#,
        r#"{"a":1,}"#,
        r#"[1,]"#,
        r#"{"a":1} trailing"#,
        r#""unterminated"#,
        r#""\uD800""#,
        r#""\x""#,
        r#"{"a":1,"a":2}"#,
        r#""\u00""#,
        "01",
        r#"true false"#,
    ] {
        assert!(Parser::parse(bad).is_err(), "should reject: {bad}");
    }
    let raw_newline = "\"a\nb\"";
    assert!(Parser::parse(raw_newline).is_err());

    // A tampered vector invariant (wrong canonical or wrong digest) fails closed.
    let condition = Parser::parse("{}").unwrap();
    let output = sha256_hex("{}");
    verify_case(&condition, "{}", &output).unwrap();
    let first = if output.starts_with('0') { "1" } else { "0" };
    let tampered = format!("{first}{}", &output[1..]);
    assert!(verify_case(&condition, "{}", &tampered).is_err());
    assert!(verify_case(&condition, "[]", &output).is_err());
}
