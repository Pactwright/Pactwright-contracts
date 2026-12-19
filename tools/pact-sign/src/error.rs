//! One error type and one exit-code table for every `pact-sign` subcommand (#160).
//!
//! | exit | `code`   | meaning                                                           |
//! |------|----------|-------------------------------------------------------------------|
//! | 0    | —        | success                                                           |
//! | 1    | `usage`  | bad arguments or malformed input: unknown command or flag,        |
//! |      |          | missing argument, invalid hex/number/JSON, missing signer key     |
//! | 2    | `verify` | well-formed input whose cryptographic check fails: signature,     |
//! |      |          | Merkle proof, receipt leaf or test-vector mismatch                |
//! | 3    | `io`     | an input that was named explicitly could not be read: missing or  |
//! |      |          | unreadable file or directory, failed stdin read, no OS randomness |
//!
//! With the global `--json` flag a failure is written to stderr as one line,
//! `{"ok":false,"code":"usage|verify|io","message":"..."}`, instead of `pact-sign: <message>`.
//! Messages never contain secret key material: errors about `PACT_SIGN_SECRET*` and `--seed`
//! describe the problem without echoing the value.

use std::fmt;

pub const EXIT_USAGE: i32 = 1;
pub const EXIT_VERIFY: i32 = 2;
pub const EXIT_IO: i32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// Exit 1: the command line or an input document is malformed.
    Usage(String),
    /// Exit 2: the input is well formed but a cryptographic check failed.
    Verify(String),
    /// Exit 3: an explicitly named input could not be read.
    Io(String),
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    pub fn verify(message: impl Into<String>) -> Self {
        Self::Verify(message.into())
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::Io(message.into())
    }

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => EXIT_USAGE,
            Self::Verify(_) => EXIT_VERIFY,
            Self::Io(_) => EXIT_IO,
        }
    }

    /// The stable machine-readable `code` of the `--json` envelope.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::Verify(_) => "verify",
            Self::Io(_) => "io",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Usage(message) | Self::Verify(message) | Self::Io(message) => message,
        }
    }

    /// `{"ok":false,"code":"...","message":"..."}` on one line, keys in that order.
    pub fn to_json(&self) -> String {
        let quote = |text: &str| serde_json::Value::from(text).to_string();
        format!(
            "{{\"ok\":false,\"code\":{},\"message\":{}}}",
            quote(self.code()),
            quote(self.message())
        )
    }

    /// Writes the error to stderr in the requested form.
    pub fn report(&self, json: bool) {
        if json {
            eprintln!("{}", self.to_json());
        } else {
            eprintln!("pact-sign: {}", self.message());
        }
    }
}

/// A bare message is a usage error, so argument parsers can keep returning `String`s and `?`
/// classifies them as exit 1. I/O and verification failures are always built explicitly.
impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self::Usage(message)
    }
}

impl From<&str> for CliError {
    fn from(message: &str) -> Self {
        Self::Usage(message.to_string())
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_and_codes_are_stable() {
        let cases = [
            (CliError::usage("u"), 1, "usage"),
            (CliError::verify("v"), 2, "verify"),
            (CliError::io("i"), 3, "io"),
        ];
        for (error, exit, code) in cases {
            assert_eq!(error.exit_code(), exit);
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn json_envelope_escapes_the_message() {
        let error = CliError::io("cannot read \"a\\b\"\nnext");
        let parsed: serde_json::Value = serde_json::from_str(&error.to_json()).unwrap();
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["code"], "io");
        assert_eq!(parsed["message"], "cannot read \"a\\b\"\nnext");
        assert_eq!(parsed.as_object().unwrap().len(), 3);
        assert!(!error.to_json().contains('\n'));
        assert!(error
            .to_json()
            .starts_with("{\"ok\":false,\"code\":\"io\",\"message\":"));
    }
}
