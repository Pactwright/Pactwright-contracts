//! Shared helpers for the offline `verify-*` subcommands: hex decoding, a small dependency-free
//! JSON reader, and the exit-code split (1 = malformed input, 2 = cryptographic mismatch).

use std::fmt;

use ed25519_dalek::{Signature, VerifyingKey};

/// Input that cannot be parsed or decoded (exit code 1) versus a well-formed claim whose
/// signature does not verify (exit code 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    Malformed(String),
    Mismatch(String),
}

impl VerifyError {
    pub fn malformed(message: impl Into<String>) -> Self {
        Self::Malformed(message.into())
    }

    pub fn mismatch(message: impl Into<String>) -> Self {
        Self::Mismatch(message.into())
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Malformed(_) => 1,
            Self::Mismatch(_) => 2,
        }
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(message) | Self::Mismatch(message) => f.write_str(message),
        }
    }
}

/// A JSON value read from a command-line argument or file.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Object(Vec<(String, Json)>),
    Array(Vec<Json>),
    String(String),
    Number(String),
    Bool(bool),
    Null,
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields
                .iter()
                .find(|(field, _)| field == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// Strings and numbers both expose their textual form, so a vector that writes an integer as
    /// `"7500000"` and one that writes it as `7500000` parse the same way.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Json::String(text) | Json::Number(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Json> {
        match self {
            Json::Object(_) => Some(self),
            _ => None,
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), VerifyError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(VerifyError::malformed(format!(
                "JSON syntax error at byte {}: expected '{}'",
                self.pos, byte as char
            )))
        }
    }

    fn parse_value(&mut self) -> Result<Json, VerifyError> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => Ok(Json::String(self.parse_string()?)),
            Some(b't') => {
                self.parse_literal("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.parse_literal("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.parse_literal("null")?;
                Ok(Json::Null)
            }
            Some(b'-') | Some(b'0'..=b'9') => Ok(Json::Number(self.parse_number()?)),
            Some(other) => Err(VerifyError::malformed(format!(
                "JSON syntax error at byte {}: unexpected character '{}'",
                self.pos, other as char
            ))),
            None => Err(VerifyError::malformed(
                "JSON syntax error: unexpected end of input",
            )),
        }
    }

    fn parse_literal(&mut self, literal: &str) -> Result<(), VerifyError> {
        if self.text[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(VerifyError::malformed(format!(
                "JSON syntax error at byte {}: expected {literal}",
                self.pos
            )))
        }
    }

    fn parse_object(&mut self) -> Result<Json, VerifyError> {
        self.expect(b'{')?;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value()?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(fields));
                }
                _ => {
                    return Err(VerifyError::malformed(format!(
                        "JSON syntax error at byte {}: expected ',' or '}}'",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<Json, VerifyError> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                _ => {
                    return Err(VerifyError::malformed(format!(
                        "JSON syntax error at byte {}: expected ',' or ']'",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, VerifyError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(ch) = self.text[self.pos..].chars().next() else {
                return Err(VerifyError::malformed(
                    "JSON syntax error: unterminated string",
                ));
            };
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let Some(escaped) = self.text[self.pos..].chars().next() else {
                        return Err(VerifyError::malformed(
                            "JSON syntax error: unterminated escape",
                        ));
                    };
                    self.pos += escaped.len_utf8();
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let hex = self.text.get(self.pos..self.pos + 4).ok_or_else(|| {
                                VerifyError::malformed("JSON syntax error: short unicode escape")
                            })?;
                            let code = u32::from_str_radix(hex, 16).map_err(|_| {
                                VerifyError::malformed("JSON syntax error: bad unicode escape")
                            })?;
                            self.pos += 4;
                            let ch = char::from_u32(code).ok_or_else(|| {
                                VerifyError::malformed("JSON syntax error: invalid unicode scalar")
                            })?;
                            out.push(ch);
                        }
                        other => {
                            return Err(VerifyError::malformed(format!(
                                "JSON syntax error: bad escape \\{other}"
                            )));
                        }
                    }
                }
                control if control < '\u{0020}' => {
                    return Err(VerifyError::malformed(
                        "JSON syntax error: unescaped control character in string",
                    ));
                }
                other => out.push(other),
            }
        }
    }

    fn parse_number(&mut self) -> Result<String, VerifyError> {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let raw = &self.text[start..self.pos];
        let valid = raw
            .chars()
            .next()
            .map(|c| c == '-' || c.is_ascii_digit())
            .unwrap_or(false)
            && raw
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'));
        if !valid {
            return Err(VerifyError::malformed(format!(
                "JSON syntax error at byte {start}: invalid number"
            )));
        }
        Ok(raw.to_string())
    }
}

/// Parses one JSON document and rejects trailing non-whitespace.
pub fn parse_json(text: &str) -> Result<Json, VerifyError> {
    let mut parser = Parser::new(text);
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(VerifyError::malformed(format!(
            "JSON syntax error at byte {}: trailing content",
            parser.pos
        )));
    }
    Ok(value)
}

/// Loads the payload argument: inline JSON, `@path`, or a path to a JSON file.
pub fn load_json_argument(argument: &str) -> Result<Json, VerifyError> {
    let trimmed = argument.trim();
    let text = if let Some(path) = trimmed.strip_prefix('@') {
        read_json_file(path)?
    } else if trimmed.starts_with('{') || trimmed.starts_with('[') {
        trimmed.to_string()
    } else {
        read_json_file(trimmed).map_err(|_| {
            VerifyError::malformed("input is neither inline JSON nor a readable JSON file path")
        })?
    };
    parse_json(&text)
}

fn read_json_file(path: &str) -> Result<String, VerifyError> {
    std::fs::read_to_string(path)
        .map_err(|error| VerifyError::malformed(format!("cannot read {path}: {error}")))
}

/// Extracts the attestation/voucher object from a flat object or from a test-vector case that
/// wraps it under `"input"`.
pub fn unwrap_payload<'a>(root: &'a Json, label: &str) -> Result<&'a Json, VerifyError> {
    let root = root
        .as_object()
        .ok_or_else(|| VerifyError::malformed(format!("{label}: expected a JSON object")))?;
    match root.get("input") {
        Some(inner @ Json::Object(_)) => Ok(inner),
        _ => Ok(root),
    }
}

pub fn required_text<'a>(object: &'a Json, field: &str) -> Result<&'a str, VerifyError> {
    object
        .get(field)
        .and_then(Json::as_text)
        .ok_or_else(|| VerifyError::malformed(format!("missing or non-scalar field {field:?}")))
}

pub fn decode_hex(label: &str, value: &str) -> Result<Vec<u8>, VerifyError> {
    let trimmed = value.trim();
    let text = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(VerifyError::malformed(format!(
            "{label}: odd-length hex ({} characters)",
            bytes.len()
        )));
    }
    if !bytes.iter().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(VerifyError::malformed(format!("{label}: not valid hex")));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0]);
        let lo = hex_nibble(pair[1]);
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => unreachable!("validated by decode_hex"),
    }
}

pub fn decode_bytes<const N: usize>(label: &str, value: &str) -> Result<[u8; N], VerifyError> {
    let raw = decode_hex(label, value)?;
    let len = raw.len();
    raw.try_into()
        .map_err(|_| VerifyError::malformed(format!("{label}: expected {N} bytes, got {len}")))
}

pub fn required_hex32(object: &Json, field: &str) -> Result<[u8; 32], VerifyError> {
    decode_bytes::<32>(field, required_text(object, field)?)
}

/// Verifies an ed25519 signature over the 32-byte digest. Malformed keys or signatures are
/// input errors (exit 1); a well-formed signature that does not verify is a mismatch (exit 2).
pub fn verify_ed25519(
    kind: &str,
    public_key_hex: &str,
    signature_hex: &str,
    digest: &[u8; 32],
) -> Result<(), VerifyError> {
    let public_key_bytes = decode_bytes::<32>("public key", public_key_hex)?;
    let verifying_key = VerifyingKey::from_bytes(&public_key_bytes)
        .map_err(|_| VerifyError::malformed("public key: not a valid ed25519 key"))?;
    let signature_bytes = decode_bytes::<64>("signature", signature_hex)?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|_| VerifyError::malformed("signature: not a valid ed25519 signature"))?;
    verifying_key
        .verify_strict(digest, &signature)
        .map_err(|_| {
            VerifyError::mismatch(format!(
                "{kind} signature does not match the attestation and public key"
            ))
        })
}

/// Parses the three common inputs: payload JSON, hex signature and hex public key. Positional
/// form is `<payload> <signature> <public-key>`; named form accepts the payload under one of
/// `payload_flags`, plus `--signature` and `--pubkey`/`--public-key`.
pub fn parse_verify_args(
    args: &[String],
    payload_flags: &[&str],
) -> Result<(String, String, String), VerifyError> {
    if args.len() == 3 && !args.iter().any(|arg| arg.starts_with("--")) {
        return Ok((args[0].clone(), args[1].clone(), args[2].clone()));
    }
    let mut payload = None;
    let mut signature = None;
    let mut public_key = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| VerifyError::malformed(format!("missing value for {flag}")))?;
        if payload_flags.contains(&flag) {
            if payload.replace(value.clone()).is_some() {
                return Err(VerifyError::malformed(format!("duplicate flag {flag}")));
            }
        } else if matches!(flag, "--signature" | "--sig") {
            if signature.replace(value.clone()).is_some() {
                return Err(VerifyError::malformed(format!("duplicate flag {flag}")));
            }
        } else if matches!(flag, "--pubkey" | "--public-key" | "--publickey" | "--key") {
            if public_key.replace(value.clone()).is_some() {
                return Err(VerifyError::malformed(format!("duplicate flag {flag}")));
            }
        } else {
            return Err(VerifyError::malformed(format!("unknown flag {flag}")));
        }
        index += 2;
    }
    Ok((
        payload
            .ok_or_else(|| VerifyError::malformed("missing payload JSON (--json or positional)"))?,
        signature.ok_or_else(|| VerifyError::malformed("missing --signature"))?,
        public_key.ok_or_else(|| VerifyError::malformed("missing --pubkey"))?,
    ))
}
