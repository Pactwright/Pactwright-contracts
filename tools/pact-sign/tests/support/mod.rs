//! Shared reader for `test-vectors/*.json` and helpers for running the `verify-*` commands.

#![allow(dead_code)]

use std::process::{Command, Output};

pub struct Case(String);

pub fn cases(name: &str) -> Vec<Case> {
    let path = format!(
        "{}/../../test-vectors/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("{\"name\""))
        .map(|line| Case(line.trim_end_matches(',').to_string()))
        .collect()
}

impl Case {
    fn field(text: &str, key: &str) -> String {
        let needle = format!("\"{key}\": ");
        let start = text
            .find(&needle)
            .unwrap_or_else(|| panic!("missing {key} in {text}"))
            + needle.len();
        let rest = &text[start..];
        if let Some(quoted) = rest.strip_prefix('"') {
            quoted[..quoted.find('"').unwrap()].to_string()
        } else {
            rest[..rest.find([',', '}']).unwrap()].trim().to_string()
        }
    }

    pub fn get(&self, key: &str) -> String {
        Self::field(&self.0, key)
    }

    pub fn input(&self, key: &str) -> String {
        let start = self.0.find("\"input\": {").unwrap();
        let end = start + self.0[start..].find('}').unwrap();
        Self::field(&self.0[start..=end], key)
    }

    pub fn raw(&self) -> &str {
        &self.0
    }

    pub fn verdict_json(&self) -> String {
        format!(
            "{{\"pact_id\":\"{}\",\"condition_hash\":\"{}\",\"envelope_hash\":\"{}\",\"verdict\":\"{}\",\"amount\":\"{}\",\"issued_ledger\":{}}}",
            self.input("pact_id"),
            self.input("condition_hash"),
            self.input("envelope_hash"),
            self.input("verdict"),
            self.input("amount"),
            self.input("issued_ledger")
        )
    }

    pub fn usage_json(&self) -> String {
        format!(
            "{{\"pact_id\":\"{}\",\"units\":{}}}",
            self.input("pact_id"),
            self.input("units")
        )
    }
}

pub fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .output()
        .unwrap()
}

pub fn assert_exit(output: &Output, expected: i32, context: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{context}: expected exit {expected}, stderr: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "{context}: command panicked: {stderr}"
    );
}

/// The public key for a signer seed, obtained from the tool's own `pubkey` command. Used only to
/// build a wrong-but-well-formed key for mismatch tests.
pub fn public_key_for_seed(seed: u8) -> String {
    let secret = stellar_strkey::Unredacted(&stellar_strkey::ed25519::PrivateKey([seed; 32]))
        .to_string()
        .as_str()
        .to_owned();
    let output = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .arg("pubkey")
        .env("PACT_SIGN_SECRET", secret)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}
