//! `pact-sign stroops`: exact conversion between decimal token amounts and `i128` stroops (#163).
//!
//! Pactwright never does money math in floating point: one token is 10,000,000 stroops (7
//! decimal places), on-chain amounts are `i128` stroops, and this module converts between the
//! two with integer arithmetic only. Every input that cannot be represented exactly is rejected
//! rather than rounded: more than 7 fractional digits, scientific notation, signs, separators,
//! negative values and anything beyond `i128::MAX` stroops.

use crate::error::CliError;

/// Stroops per whole token.
pub const STROOPS_PER_UNIT: i128 = 10_000_000;
/// Fractional digits a stroop amount can carry.
pub const DECIMALS: usize = 7;

const USAGE: &str = "usage: pact-sign stroops (--to-stroops <decimal> | --from-stroops <i128>)";

/// Parses an unsigned run of ASCII digits into an `i128`, failing on overflow.
fn digits_to_i128(digits: &str, what: &str) -> Result<i128, String> {
    let mut value: i128 = 0;
    for byte in digits.bytes() {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(i128::from(byte - b'0')))
            .ok_or_else(|| format!("{what} exceeds i128::MAX stroops"))?;
    }
    Ok(value)
}

fn reject_sign_and_notation(text: &str, what: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if text.starts_with('-') {
        return Err(format!("{what} `{text}` is negative; amounts must be >= 0"));
    }
    if text.starts_with('+') {
        return Err(format!(
            "{what} `{text}` has a sign; write the plain number"
        ));
    }
    if text.contains(['e', 'E']) {
        return Err(format!(
            "{what} `{text}` uses scientific notation; write every digit"
        ));
    }
    Ok(())
}

/// `"1"` → `10_000_000`, `"0.0000001"` → `1`. Integer-only; rejects anything inexact.
pub fn decimal_to_stroops(text: &str) -> Result<i128, String> {
    reject_sign_and_notation(text, "decimal amount")?;
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "decimal amount `{text}` must be digits with an optional `.` and up to {DECIMALS} fractional digits"
        ));
    }
    let fraction = fraction.unwrap_or("");
    if text.contains('.') && fraction.is_empty() {
        return Err(format!(
            "decimal amount `{text}` ends with `.`; drop it or add digits"
        ));
    }
    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "decimal amount `{text}` must be digits with an optional `.` and up to {DECIMALS} fractional digits"
        ));
    }
    if fraction.len() > DECIMALS {
        return Err(format!(
            "decimal amount `{text}` has {} fractional digits; stroops allow at most {DECIMALS}",
            fraction.len()
        ));
    }
    let whole = digits_to_i128(whole, "decimal amount")?;
    let padded = format!("{fraction:0<DECIMALS$}");
    let fraction = digits_to_i128(&padded, "decimal amount")?;
    whole
        .checked_mul(STROOPS_PER_UNIT)
        .and_then(|v| v.checked_add(fraction))
        .ok_or_else(|| format!("decimal amount `{text}` exceeds i128::MAX stroops"))
}

/// Parses a non-negative stroop count written as plain digits.
pub fn parse_stroops(text: &str) -> Result<i128, String> {
    reject_sign_and_notation(text, "stroop amount")?;
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "stroop amount `{text}` must be a whole number of stroops (digits only)"
        ));
    }
    digits_to_i128(text, "stroop amount")
}

/// `10_000_000` → `"1.0000000"`. Always prints all 7 fractional digits.
pub fn stroops_to_decimal(stroops: i128) -> Result<String, String> {
    if stroops < 0 {
        return Err(format!(
            "stroop amount {stroops} is negative; amounts must be >= 0"
        ));
    }
    Ok(format!(
        "{}.{:0width$}",
        stroops / STROOPS_PER_UNIT,
        stroops % STROOPS_PER_UNIT,
        width = DECIMALS
    ))
}

enum Direction {
    ToStroops(String),
    FromStroops(String),
}

/// Run `stroops`: prints the converted amount on stdout; any rejected input exits 1.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let mut direction: Option<Direction> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg, None),
        };
        let value = |i: &mut usize| -> Result<String, CliError> {
            if let Some(value) = inline.clone() {
                return Ok(value);
            }
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| CliError::usage(format!("{flag} requires a value\n{USAGE}")))
        };
        let next = match flag {
            "--to-stroops" => Direction::ToStroops(value(&mut i)?),
            "--from-stroops" => Direction::FromStroops(value(&mut i)?),
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument `{other}` for stroops\n{USAGE}"
                )))
            }
        };
        if direction.replace(next).is_some() {
            return Err(CliError::usage(format!(
                "pass exactly one of --to-stroops or --from-stroops\n{USAGE}"
            )));
        }
        i += 1;
    }
    match direction {
        Some(Direction::ToStroops(text)) => println!("{}", decimal_to_stroops(&text)?),
        Some(Direction::FromStroops(text)) => {
            println!("{}", stroops_to_decimal(parse_stroops(&text)?)?)
        }
        None => {
            return Err(CliError::usage(format!(
                "missing --to-stroops or --from-stroops\n{USAGE}"
            )))
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroops_decimal_examples_convert_exactly() {
        for (decimal, stroops) in [
            ("0", 0),
            ("0.0000001", 1),
            ("1", 10_000_000),
            ("1.5", 15_000_000),
            ("0.75", 7_500_000),
            ("007.0000010", 70_000_010),
            ("922337203685.4775807", 9_223_372_036_854_775_807),
        ] {
            assert_eq!(decimal_to_stroops(decimal), Ok(stroops), "{decimal}");
        }
    }

    #[test]
    fn stroops_round_trip_is_lossless() {
        for stroops in [0, 1, 9, 10_000_000, 12_345_678_901, i128::MAX] {
            let decimal = stroops_to_decimal(stroops).unwrap();
            assert_eq!(decimal_to_stroops(&decimal), Ok(stroops), "{decimal}");
        }
        assert_eq!(stroops_to_decimal(1).unwrap(), "0.0000001");
        assert_eq!(stroops_to_decimal(10_000_000).unwrap(), "1.0000000");
    }

    #[test]
    fn stroops_rejects_inexact_or_signed_input() {
        for bad in [
            "",
            "0.00000001",
            "1e7",
            "1E-7",
            "-1",
            "-0.5",
            "+1",
            "1.",
            ".5",
            "1.2.3",
            "1,000",
            "1_000",
            " 1",
            "1 ",
            "0x10",
            "NaN",
            "inf",
        ] {
            assert!(decimal_to_stroops(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn stroops_overflow_is_rejected_not_wrapped() {
        let max = stroops_to_decimal(i128::MAX).unwrap();
        assert_eq!(decimal_to_stroops(&max), Ok(i128::MAX));
        // One stroop past i128::MAX, then a whole part that overflows before the fraction.
        let (whole, fraction) = max.split_once('.').unwrap();
        let next_fraction = fraction.parse::<u32>().unwrap() + 1;
        assert!(decimal_to_stroops(&format!("{whole}.{next_fraction:07}")).is_err());
        assert!(decimal_to_stroops(&format!("{whole}0")).is_err());
        assert!(parse_stroops("170141183460469231731687303715884105728").is_err());
        assert_eq!(
            parse_stroops("170141183460469231731687303715884105727"),
            Ok(i128::MAX)
        );
        assert!(stroops_to_decimal(-1).is_err());
        assert!(parse_stroops("-1").unwrap_err().contains("negative"));
    }
}
