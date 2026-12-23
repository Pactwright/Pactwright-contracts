//! Schema checks for every committed `test-vectors/*.json` file.
//!
//! The kit consumes these files directly, so a dropped field, an uppercase hex
//! digit, or a short hash must fail here before it reaches downstream suites.
//! No external Cargo dependency is added: the validator uses a small strict
//! JSON parser (objects, arrays, strings with full escape support, numbers,
//! booleans, nulls) that rejects malformed input.

use super::std::{
    collections::BTreeSet,
    format, fs,
    path::{Path, PathBuf},
    string::{String, ToString},
    vec::Vec,
};

const EXPECTED_FILES: [&str; 9] = [
    "condition_hash.json",
    "delivery_receipt.json",
    "merkle.json",
    "nonce.json",
    "pact_id.json",
    "receipt_leaf.json",
    "release_rule.json",
    "usage_voucher.json",
    "verdict_attestation.json",
];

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

    fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(entries) => Some(entries),
            _ => None,
        }
    }

    fn is_number(&self) -> bool {
        matches!(self, Json::Number(_))
    }

    fn type_name(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "boolean",
            Json::Number(_) => "number",
            Json::String(_) => "string",
            Json::Array(_) => "array",
            Json::Object(_) => "object",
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

fn require_field<'a>(obj: &'a Json, key: &str, ctx: &str) -> Result<&'a Json, String> {
    obj.get(key)
        .ok_or_else(|| format!("{ctx}: missing required field `{key}`"))
}

fn require_string<'a>(obj: &'a Json, key: &str, ctx: &str) -> Result<&'a str, String> {
    let value = require_field(obj, key, ctx)?;
    value.as_str().ok_or_else(|| {
        format!(
            "{ctx}: `{key}` must be a string, found {}",
            value.type_name()
        )
    })
}

fn require_object<'a>(obj: &'a Json, key: &str, ctx: &str) -> Result<&'a Json, String> {
    let value = require_field(obj, key, ctx)?;
    if value.as_object().is_none() {
        return Err(format!(
            "{ctx}: `{key}` must be an object, found {}",
            value.type_name()
        ));
    }
    Ok(value)
}

fn require_number(obj: &Json, key: &str, ctx: &str) -> Result<(), String> {
    let value = require_field(obj, key, ctx)?;
    if !value.is_number() {
        return Err(format!(
            "{ctx}: `{key}` must be a number, found {}",
            value.type_name()
        ));
    }
    Ok(())
}

fn require_bool(obj: &Json, key: &str, ctx: &str) -> Result<(), String> {
    let value = require_field(obj, key, ctx)?;
    if !matches!(value, Json::Bool(_)) {
        return Err(format!(
            "{ctx}: `{key}` must be a boolean, found {}",
            value.type_name()
        ));
    }
    Ok(())
}

fn require_string_or_number(obj: &Json, key: &str, ctx: &str) -> Result<(), String> {
    let value = require_field(obj, key, ctx)?;
    if value.as_str().is_none() && !value.is_number() {
        return Err(format!(
            "{ctx}: `{key}` must be a string or number, found {}",
            value.type_name()
        ));
    }
    Ok(())
}

fn validate_hex(value: &str, len: usize, ctx: &str) -> Result<(), String> {
    if value.len() != len {
        return Err(format!(
            "{ctx}: expected {len} lowercase hex characters, found {}",
            value.len()
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(format!("{ctx}: must contain lowercase hex only (0-9a-f)"));
    }
    Ok(())
}

fn validate_hex_field(obj: &Json, key: &str, len: usize, ctx: &str) -> Result<(), String> {
    let value = require_string(obj, key, ctx)?;
    validate_hex(value, len, &format!("{ctx}.{key}"))
}

fn validate_var_hex_field(obj: &Json, key: &str, ctx: &str) -> Result<(), String> {
    let value = require_string(obj, key, ctx)?;
    if value.is_empty() || value.len() % 2 != 0 {
        return Err(format!(
            "{ctx}.{key}: expected a non-empty even-length hex string"
        ));
    }
    validate_hex(value, value.len(), &format!("{ctx}.{key}"))
}

fn validate_signer_fields(case: &Json, ctx: &str) -> Result<(), String> {
    validate_hex_field(case, "signer_seed", 64, ctx)?;
    validate_hex_field(case, "signer_public_key", 64, ctx)?;
    validate_hex_field(case, "signature", 128, ctx)?;
    Ok(())
}

fn validate_case(file: &str, case: &Json, index: usize) -> Result<String, String> {
    let ctx = format!("{file} case #{}", index + 1);
    let name = require_string(case, "name", &ctx)?;
    if name.is_empty() {
        return Err(format!("{ctx}: `name` must not be empty"));
    }
    let case_ctx = format!("{file} case `{name}`");
    let input = require_object(case, "input", &case_ctx)?;
    let output = require_string(case, "output", &case_ctx)?;
    if output.is_empty() {
        return Err(format!("{case_ctx}: `output` must not be empty"));
    }

    match file {
        "nonce.json" => {
            require_string(input, "idempotency_key", &case_ctx)?;
            if !output.bytes().all(|b| b.is_ascii_digit()) || output.parse::<u64>().is_err() {
                return Err(format!("{case_ctx}: `output` must be a decimal u64 string"));
            }
        }
        "pact_id.json" => {
            for key in ["contract", "buyer", "seller"] {
                let value = require_string(input, key, &case_ctx)?;
                if value.is_empty() {
                    return Err(format!("{case_ctx}.input.{key}: must not be empty"));
                }
            }
            require_string_or_number(input, "nonce", &case_ctx)?;
            validate_hex_field(input, "condition_hash", 64, &case_ctx)?;
            validate_hex_field(case, "output", 64, &case_ctx)?;
            validate_var_hex_field(case, "preimage", &case_ctx)?;
        }
        "condition_hash.json" => {
            require_object(input, "condition", &case_ctx)?;
            let canonical = require_string(case, "canonical", &case_ctx)?;
            let parsed = Parser::parse(canonical)
                .map_err(|e| format!("{case_ctx}.canonical: invalid JSON: {e}"))?;
            if parsed.as_object().is_none() {
                return Err(format!("{case_ctx}.canonical: must be a JSON object"));
            }
            validate_hex_field(case, "output", 64, &case_ctx)?;
        }
        "verdict_attestation.json" => {
            validate_hex_field(input, "pact_id", 64, &case_ctx)?;
            validate_hex_field(input, "condition_hash", 64, &case_ctx)?;
            validate_hex_field(input, "envelope_hash", 64, &case_ctx)?;
            let verdict = require_string(input, "verdict", &case_ctx)?;
            if !matches!(verdict, "Allow" | "Deny") {
                return Err(format!("{case_ctx}.input.verdict: expected Allow or Deny"));
            }
            require_string_or_number(input, "amount", &case_ctx)?;
            require_number(input, "issued_ledger", &case_ctx)?;
            validate_hex_field(case, "output", 64, &case_ctx)?;
            validate_var_hex_field(case, "xdr", &case_ctx)?;
            validate_signer_fields(case, &case_ctx)?;
        }
        "usage_voucher.json" => {
            validate_hex_field(input, "pact_id", 64, &case_ctx)?;
            require_number(input, "units", &case_ctx)?;
            validate_hex_field(case, "output", 64, &case_ctx)?;
            validate_var_hex_field(case, "xdr", &case_ctx)?;
            validate_signer_fields(case, &case_ctx)?;
        }
        "delivery_receipt.json" => {
            validate_hex_field(input, "pact_id", 64, &case_ctx)?;
            require_string(input, "body_utf8", &case_ctx)?;
            validate_hex_field(input, "body_sha256", 64, &case_ctx)?;
            validate_hex_field(case, "output", 64, &case_ctx)?;
            validate_signer_fields(case, &case_ctx)?;
        }
        "receipt_leaf.json" => {
            validate_hex_field(input, "pact_id", 64, &case_ctx)?;
            require_number(input, "transition", &case_ctx)?;
            require_string_or_number(input, "to_seller", &case_ctx)?;
            require_string_or_number(input, "to_buyer", &case_ctx)?;
            match require_field(input, "envelope_hash", &case_ctx)? {
                Json::Null => {}
                Json::String(value) => {
                    validate_hex(value, 64, &format!("{case_ctx}.input.envelope_hash"))?
                }
                other => {
                    return Err(format!(
                        "{case_ctx}.input.envelope_hash: must be 64-char lowercase hex or null, found {}",
                        other.type_name()
                    ))
                }
            }
            require_number(input, "ledger", &case_ctx)?;
            validate_hex_field(case, "output", 64, &case_ctx)?;
        }
        "merkle.json" => {
            let has_pair = input.get("a").is_some() || input.get("b").is_some();
            let has_leaves = input.get("leaves").is_some();
            match (has_pair, has_leaves) {
                (true, false) => {
                    validate_hex_field(input, "a", 64, &case_ctx)?;
                    validate_hex_field(input, "b", 64, &case_ctx)?;
                }
                (false, true) => {
                    let leaves = require_field(input, "leaves", &case_ctx)?;
                    let leaves = leaves
                        .as_array()
                        .ok_or_else(|| format!("{case_ctx}.input.leaves: must be an array"))?;
                    if leaves.is_empty() {
                        return Err(format!("{case_ctx}.input.leaves: must not be empty"));
                    }
                    for (i, leaf) in leaves.iter().enumerate() {
                        let text = leaf.as_str().ok_or_else(|| {
                            format!(
                                "{case_ctx}.input.leaves[{i}]: must be a hex string, found {}",
                                leaf.type_name()
                            )
                        })?;
                        validate_hex(text, 64, &format!("{case_ctx}.input.leaves[{i}]"))?;
                    }
                }
                _ => {
                    return Err(format!(
                        "{case_ctx}: merkle case must have either `a` and `b`, or `leaves`"
                    ))
                }
            }
            validate_hex_field(case, "output", 64, &case_ctx)?;
            if let Some(entries) = case.as_object() {
                for (key, value) in entries {
                    if let Some(index) = key.strip_prefix("proof_for_leaf_") {
                        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
                            return Err(format!("{case_ctx}.{key}: bad proof index"));
                        }
                        let proof = value.as_array().ok_or_else(|| {
                            format!("{case_ctx}.{key}: must be an array of hex strings")
                        })?;
                        for (i, node) in proof.iter().enumerate() {
                            let text = node.as_str().ok_or_else(|| {
                                format!(
                                    "{case_ctx}.{key}[{i}]: must be a hex string, found {}",
                                    node.type_name()
                                )
                            })?;
                            validate_hex(text, 64, &format!("{case_ctx}.{key}[{i}]"))?;
                        }
                    }
                }
            }
        }
        "release_rule.json" => {
            require_string(input, "state", &case_ctx)?;
            require_bool(input, "metered", &case_ctx)?;
            require_string(input, "silence", &case_ctx)?;
            require_number(input, "verdict_deadline", &case_ctx)?;
            require_number(input, "settle_deadline", &case_ctx)?;
            require_number(input, "ledger", &case_ctx)?;
            if !matches!(output, "released" | "not_releasable" | "invalid_state") {
                return Err(format!(
                    "{case_ctx}: `output` must be released, not_releasable or invalid_state"
                ));
            }
        }
        other => return Err(format!("unsupported vector file `{other}`")),
    }

    Ok(name.to_string())
}

fn validate_vector_file(file: &str, text: &str) -> Result<usize, String> {
    if !EXPECTED_FILES.contains(&file) {
        return Err(format!("unsupported vector file `{file}`"));
    }
    let root = Parser::parse(text).map_err(|e| format!("{file}: invalid JSON: {e}"))?;
    if root.as_object().is_none() {
        return Err(format!("{file}: top level must be a JSON object"));
    }
    match require_field(&root, "version", file)? {
        Json::Number(version) if version == "1" => {}
        other => {
            return Err(format!(
                "{file}: `version` must be the number 1, found {}",
                other.type_name()
            ))
        }
    }
    let formula = require_string(&root, "formula", file)?;
    if formula.is_empty() {
        return Err(format!("{file}: `formula` must not be empty"));
    }
    if let Some(notes) = root.get("notes") {
        if notes.as_str().is_none() {
            return Err(format!(
                "{file}: `notes` must be a string, found {}",
                notes.type_name()
            ));
        }
    }
    let cases = require_field(&root, "cases", file)?;
    let cases = cases
        .as_array()
        .ok_or_else(|| format!("{file}: `cases` must be an array"))?;
    if cases.is_empty() {
        return Err(format!("{file}: `cases` must not be empty"));
    }
    let mut names = BTreeSet::new();
    for (index, case) in cases.iter().enumerate() {
        if case.as_object().is_none() {
            return Err(format!(
                "{file} case #{}: must be an object, found {}",
                index + 1,
                case.type_name()
            ));
        }
        let name = validate_case(file, case, index)?;
        if !names.insert(name.clone()) {
            return Err(format!("{file}: duplicate case name `{name}`"));
        }
    }
    Ok(cases.len())
}

fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors")
}

#[test]
fn committed_vector_files_match_schema() {
    // scripts/gen_vectors.sh rewrites the files while this filter is selected;
    // skip the read-only schema pass during that write to avoid observing a
    // half-written vector. Normal `cargo test` always runs this check.
    if super::std::env::var("PACTWRIGHT_WRITE_VECTORS").as_deref() == Ok("1") {
        return;
    }
    let dir = vectors_dir();
    let mut seen = BTreeSet::new();
    let mut checked = 0usize;
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        let text = fs::read_to_string(&path).unwrap();
        let cases = validate_vector_file(&file, &text)
            .unwrap_or_else(|e| panic!("schema validation failed: {e}"));
        assert!(cases > 0, "{file}: must contain at least one case");
        checked += 1;
        seen.insert(file);
    }
    assert!(checked > 0, "no test-vector JSON files found");
    for expected in EXPECTED_FILES {
        assert!(
            seen.contains(expected),
            "missing committed vector file test-vectors/{expected}"
        );
    }
}

#[test]
fn accepts_zero_padded_lowercase_hex_of_exact_length() {
    validate_hex(&format!("00{}", "11".repeat(31)), 64, "zero padded").unwrap();
    validate_hex(&"00".repeat(32), 64, "all zero").unwrap();
    validate_hex(&"ff".repeat(64), 128, "signature").unwrap();
    assert!(validate_hex(&"11".repeat(31), 64, "short").is_err());
    assert!(validate_hex(&format!("00{}", "11".repeat(32)), 64, "long").is_err());
    assert!(validate_hex(&"AB".repeat(32), 64, "uppercase").is_err());
    assert!(validate_hex(&"gg".repeat(32), 64, "non hex").is_err());
    assert!(validate_hex(&"00".repeat(64), 64, "signature len").is_err());
}

#[test]
fn rejects_invalid_json_and_wrong_root_shape() {
    for bad in [
        "",
        "{",
        "{\"version\":1,\"formula\":\"f\",\"cases\":[}",
        "{\"version\":1,\"formula\":\"f\",\"cases\":[],}",
        "{\"version\":1,\"formula\":\"f\",\"cases\":[]} trailing",
        "{\"version\":01,\"formula\":\"f\",\"cases\":[]}",
        "{\"a\":1,\"a\":2}",
    ] {
        assert!(Parser::parse(bad).is_err(), "should reject: {bad}");
    }
    for bad in [
        "\"\\uD800\"",
        "\"\\x\"",
        "\"raw\nnewline\"",
        "\"unterminated",
    ] {
        assert!(Parser::parse(bad).is_err(), "should reject: {bad}");
    }
    for invalid in [
        "[]",
        "{\"formula\":\"f\",\"cases\":[{}]}",
        "{\"version\":2,\"formula\":\"f\",\"cases\":[{}]}",
        "{\"version\":1,\"formula\":\"\",\"cases\":[{}]}",
        "{\"version\":1,\"formula\":\"f\"}",
        "{\"version\":1,\"formula\":\"f\",\"cases\":[]}",
        "{\"version\":1,\"formula\":\"f\",\"notes\":5,\"cases\":[{}]}",
    ] {
        assert!(
            validate_vector_file("nonce.json", invalid).is_err(),
            "should reject: {invalid}"
        );
    }
}

#[test]
fn rejects_missing_fields_and_bad_types() {
    let base = r#"{"version":1,"formula":"f","cases":[{"name":"c","input":{"idempotency_key":""},"output":"1"}]}"#;
    validate_vector_file("nonce.json", base).unwrap();
    for bad in [
        r#"{"version":1,"formula":"f","cases":[{"input":{"idempotency_key":""},"output":"1"}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"c","output":"1"}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"c","input":{"idempotency_key":""}}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"","input":{"idempotency_key":""},"output":"1"}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"c","input":[],"output":"1"}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"c","input":{},"output":"1"}]}"#,
        r#"{"version":1,"formula":"f","cases":[{"name":"c","input":{"idempotency_key":""},"output":"abc"}]}"#,
    ] {
        assert!(
            validate_vector_file("nonce.json", bad).is_err(),
            "should reject: {bad}"
        );
    }
    assert!(validate_vector_file("unknown.json", base).is_err());
}

#[test]
fn rejects_uppercase_short_and_long_hash_and_signature_fields() {
    let h64 = "ab".repeat(32);
    let h128 = "cd".repeat(64);
    let verdict = |signature: &str, xdr: &str| {
        format!(
            concat!(
                r#"{{"version":1,"formula":"f","cases":[{{"name":"Allow","input":{{"pact_id":"{0}","#,
                r#""condition_hash":"{0}","envelope_hash":"{0}","verdict":"Allow","#,
                r#""amount":"1","issued_ledger":2}},"xdr":"{2}","output":"{0}","#,
                r#""signer_seed":"{0}","signer_public_key":"{0}","signature":"{1}"}}]}}"#
            ),
            h64, signature, xdr
        )
    };
    validate_vector_file("verdict_attestation.json", &verdict(&h128, "00")).unwrap();
    // 64 hex where 128 is required (short signature)
    assert!(validate_vector_file("verdict_attestation.json", &verdict(&h64, "00")).is_err());
    // uppercase signature
    assert!(validate_vector_file(
        "verdict_attestation.json",
        &verdict(&h128.to_uppercase(), "00")
    )
    .is_err());
    // uppercase 32-byte hash
    let permissive = verdict(&h128, "00");
    // odd-length xdr
    assert!(validate_vector_file("verdict_attestation.json", &verdict(&h128, "0")).is_err());
    // 63-char hash (truncated leading zero)
    let truncated = permissive.replacen(&h64, &h64[..63], 1);
    assert!(validate_vector_file("verdict_attestation.json", &truncated).is_err());
    // 66-char hash (overlong)
    let overlong = permissive.replacen(&h64, &format!("{h64}00"), 1);
    assert!(validate_vector_file("verdict_attestation.json", &overlong).is_err());
    // uppercase hex in a hash field
    let upper = permissive.replacen(&h64, &h64.to_uppercase(), 1);
    assert!(validate_vector_file("verdict_attestation.json", &upper).is_err());
}

#[test]
fn rejects_duplicate_case_names_within_a_file() {
    let duplicate = r#"{"version":1,"formula":"f","cases":[{"name":"same","input":{"idempotency_key":""},"output":"1"},{"name":"same","input":{"idempotency_key":"a"},"output":"1"}]}"#;
    let err = validate_vector_file("nonce.json", duplicate).unwrap_err();
    assert!(
        err.contains("duplicate case name"),
        "unexpected error: {err}"
    );
}
