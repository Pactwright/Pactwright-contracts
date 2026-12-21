//! Bolero property tests (ROADMAP C-16, C-57…C-60). They run under `cargo test` with a bounded
//! number of iterations and replay the committed boundary seeds in `fuzz/corpus/`; see
//! `fuzz/README.md` for the layout and for longer runs with `cargo bolero test`.

use std::{
    format,
    fs,
    path::{Path, PathBuf},
    process::Command,
    string::String,
    vec,
    vec::Vec,
};

use ed25519_dalek::Signer;
use soroban_sdk::BytesN;

use super::*;
use crate::{storage::GRACE_LEDGERS, Error, PactState, Verdict};

const ITERATIONS: usize = 200;
/// Keeps ledger jumps inside the TTL of every entry the test env created.
const MAX_JUMP: u32 = 20_000;
/// The seed corpus must stay small enough to commit as plain text.
const MAX_CORPUS_BYTES: usize = 4096;

pub(super) fn seed_dir(target: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/corpus")).join(target)
}

/// Parse one seed line into exactly `fields` decimal integers. Any other content is an error,
/// so a malformed committed seed fails the test instead of being skipped.
pub(super) fn parse_seed(line: &str, fields: usize) -> Result<Vec<i128>, String> {
    if line.is_empty() || line.len() > 128 {
        return Err(format!("bad seed length: {line:?}"));
    }
    if !line.is_ascii() {
        return Err(format!("non-ASCII seed: {line:?}"));
    }
    let mut values = Vec::new();
    for part in line.split(',') {
        let digits = part.strip_prefix('-').unwrap_or(part);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("bad field {part:?} in {line:?}"));
        }
        let value: i128 = part
            .parse()
            .map_err(|_| format!("field out of range: {part:?}"))?;
        values.push(value);
    }
    if values.len() != fields {
        return Err(format!(
            "expected {fields} fields, got {}: {line:?}",
            values.len()
        ));
    }
    Ok(values)
}

fn read_seed_lines(dir: &Path, fields: usize) -> Result<Vec<Vec<i128>>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("missing seed dir {dir:?}: {e}"))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("txt"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no seed files in {dir:?}"));
    }
    let mut out = Vec::new();
    for path in paths {
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("seed {} is not UTF-8 text: {e}", path.display()))?;
        let line = raw.strip_suffix('\n').unwrap_or(&raw);
        if line.contains('\n') {
            return Err(format!("seed {} has more than one line", path.display()));
        }
        let values = parse_seed(line, fields)
            .map_err(|e| format!("seed {}: {e}", path.display()))?;
        out.push(values);
    }
    Ok(out)
}

/// Committed seeds first, then bolero's random cases.
pub(super) fn seed_lines(target: &str, fields: usize) -> Vec<Vec<i128>> {
    let dir = seed_dir(target);
    read_seed_lines(&dir, fields)
        .unwrap_or_else(|e| panic!("{e}; run scripts/seed_fuzz_corpus.sh"))
}

fn sign_usage_with(f: &Fixture, key: &SigningKey, pact_id: &BytesN<32>, units: u32) -> BytesN<64> {
    let voucher = crate::UsageVoucher {
        pact_id: pact_id.clone(),
        units,
    };
    let digest = hashing::usage_message(&f.env, &voucher);
    BytesN::from_array(&f.env, &key.sign(&digest.to_array()).to_bytes())
}

fn check_amounts(
    cap_raw: u64,
    amount_raw: u64,
    actual_raw: u64,
    wild_actual: i64,
    deny: bool,
    settle: bool,
) {
    let f = Fixture::new();
    let cap = 1 + (cap_raw % FUNDS as u64) as i128;
    let mut params = f.params(1);
    params.cap = cap;
    let pact_id = f.pact.open(&params);

    if deny {
        f.verdict(&pact_id, Verdict::Deny, 0);
        f.pact.release(&pact_id);
    } else {
        let amount = 1 + (amount_raw % cap as u64) as i128;
        f.verdict(&pact_id, Verdict::Allow, amount);
        // An arbitrary amount either settles legitimately or is rejected.
        let _ = f.pact.try_settle(&pact_id, &(wild_actual as i128));
        if f.pact.get_pact(&pact_id).state != PactState::Settled {
            if settle {
                let actual = 1 + (actual_raw % amount as u64) as i128;
                f.pact.settle(&pact_id, &actual);
            } else {
                f.advance_to(params.settle_deadline + 1);
                f.pact.release(&pact_id);
            }
        }
    }

    let pact = f.pact.get_pact(&pact_id);
    assert!(pact.state.is_terminal());
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
    assert!(pact.paid_to_seller <= pact.allowed_amount || deny);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(f.balance(&f.buyer) + f.balance(&f.seller), FUNDS);
}

/// Invariant 2 under random amounts and paths: at the terminal state
/// `paid_to_seller + returned_to_buyer == cap`, the escrow is empty and no token is lost.
#[test]
fn fuzz_amounts_always_sum_to_cap() {
    for seed in seed_lines("fuzz_amounts_always_sum_to_cap", 6) {
        assert!(seed[4] == 0 || seed[4] == 1, "deny flag must be 0 or 1");
        assert!(seed[5] == 0 || seed[5] == 1, "settle flag must be 0 or 1");
        check_amounts(
            seed[0] as u64,
            seed[1] as u64,
            seed[2] as u64,
            seed[3] as i64,
            seed[4] != 0,
            seed[5] != 0,
        );
    }

    bolero::check!()
        .with_type::<(u64, u64, u64, i64, bool, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(cap_raw, amount_raw, actual_raw, wild_actual, deny, settle)| {
                check_amounts(cap_raw, amount_raw, actual_raw, wild_actual, deny, settle);
            },
        );
}

fn check_verdict(sig_lo: [u8; 32], sig_hi: [u8; 32], field: u8, tweak: u64) {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);

    // Random signature.
    let mut random = [0u8; 64];
    random[..32].copy_from_slice(&sig_lo);
    random[32..].copy_from_slice(&sig_hi);
    let random = BytesN::from_array(&f.env, &random);
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &attestation, &random)
        .is_err());

    // Valid signature, one field changed afterwards.
    let signature = f.sign(&attestation);
    let mut changed = attestation.clone();
    match field % 4 {
        0 => changed.amount = 1 + (tweak % CAP as u64) as i128,
        1 => {
            let mut h = changed.envelope_hash.to_array();
            h[(tweak % 32) as usize] ^= 1 + (tweak % 255) as u8;
            changed.envelope_hash = BytesN::from_array(&f.env, &h);
        }
        2 => changed.verdict = Verdict::Deny,
        _ => changed.issued_ledger = START_LEDGER - 1 - (tweak % 100) as u32,
    }
    if changed != attestation {
        assert!(f
            .pact
            .try_record_verdict(&pact_id, &changed, &signature)
            .is_err());
    }
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
}

/// A verdict is never recorded without the verifier's signature over the exact attestation.
#[test]
fn fuzz_verdict_requires_valid_signature() {
    for seed in seed_lines("fuzz_verdict_requires_valid_signature", 3) {
        let sig_fill = seed[0] as u8;
        let sig = [sig_fill; 32];
        check_verdict(sig, sig, seed[1] as u8, seed[2] as u64);
    }

    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], u8, u64)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(sig_lo, sig_hi, field, tweak)| {
            check_verdict(sig_lo, sig_hi, field, tweak);
        });
}

fn check_metered(cap_raw: u64, price_raw: u64, units_raw: u64) {
    let f = Fixture::new();
    let cap = 1 + (cap_raw % FUNDS as u64) as i128;
    let unit_price = 1 + (price_raw % cap as u64) as i128;
    let units = (units_raw % (cap as u64 + 1)) as u32;
    let mut params = f.metered_params(1);
    params.cap = cap;
    if let Metering::Units(terms) = &mut params.meter {
        terms.unit_price = unit_price;
    }
    let pact_id = f.pact.open(&params);

    let product = i128::from(units) * unit_price;
    if product <= cap {
        f.pact
            .close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units));
        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Settled);
        assert_eq!(pact.paid_to_seller, product);
        assert_eq!(pact.returned_to_buyer, cap - product);
        assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
        assert_eq!(f.balance(&f.seller), product);
        assert_eq!(f.balance(&f.buyer), FUNDS - product);
        assert_eq!(f.escrow_balance(), 0);
    } else {
        assert_eq!(
            f.pact
                .try_close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units)),
            Err(Ok(Error::InvalidAmount))
        );
        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Funded);
        assert_eq!(pact.paid_to_seller, 0);
        assert_eq!(pact.returned_to_buyer, 0);
        assert_eq!(f.balance(&f.seller), 0);
        assert_eq!(f.balance(&f.buyer), FUNDS - cap);
        assert_eq!(f.escrow_balance(), cap);
    }
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );
}

/// Metered invariant 2: a successful `close_meter` pays `units × unit_price` to the seller and
/// returns the rest to the buyer, while an over-cap product is rejected without moving funds.
#[test]
fn fuzz_metered_amounts_sum_to_cap() {
    for seed in seed_lines("fuzz_metered_amounts_sum_to_cap", 3) {
        check_metered(seed[0] as u64, seed[1] as u64, seed[2] as u64);
    }

    bolero::check!()
        .with_type::<(u64, u64, u64)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(cap_raw, price_raw, units_raw)| {
            check_metered(cap_raw, price_raw, units_raw);
        });
}

fn check_usage(
    sig_lo: [u8; 32],
    signed_raw: u32,
    other_raw: u32,
    byte_idx: u8,
    key_seed: u8,
) {
    let f = Fixture::new();
    let unit_price = 1_000i128;
    let max_units = (CAP / unit_price) as u32;
    let signed_units = signed_raw % (max_units + 1);
    let other_units = (signed_units + 1 + other_raw % max_units) % (max_units + 1);

    let pact_id = f.pact.open(&f.metered_params(1));
    let other_pact = f.pact.open(&f.metered_params(2));
    let signature = f.sign_usage(&pact_id, signed_units);

    let mut random = [0u8; 64];
    random[..32].copy_from_slice(&sig_lo);
    random[32..].copy_from_slice(&sig_lo);
    let random = BytesN::from_array(&f.env, &random);
    assert!(f
        .pact
        .try_close_meter(&pact_id, &signed_units, &random)
        .is_err());

    let mut flipped = signature.to_array();
    flipped[(byte_idx % 64) as usize] ^= 0x01;
    let flipped = BytesN::from_array(&f.env, &flipped);
    assert!(f
        .pact
        .try_close_meter(&pact_id, &signed_units, &flipped)
        .is_err());

    assert!(f
        .pact
        .try_close_meter(&pact_id, &other_units, &signature)
        .is_err());
    if signed_units > 0 {
        assert!(f
            .pact
            .try_close_meter(&pact_id, &(signed_units - 1), &signature)
            .is_err());
    }
    assert!(f
        .pact
        .try_close_meter(&other_pact, &signed_units, &signature)
        .is_err());

    let foreign_key = signing_key(1 + key_seed % 8);
    let foreign = sign_usage_with(&f, &foreign_key, &pact_id, signed_units);
    assert!(f
        .pact
        .try_close_meter(&pact_id, &signed_units, &foreign)
        .is_err());

    for id in [&pact_id, &other_pact] {
        let pact = f.pact.get_pact(id);
        assert_eq!(pact.state, PactState::Funded);
        assert_eq!(pact.paid_to_seller, 0);
    }
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), 2 * CAP);

    f.pact.close_meter(&pact_id, &signed_units, &signature);
    let pact = f.pact.get_pact(&pact_id);
    let product = i128::from(signed_units) * unit_price;
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, product);
    assert_eq!(pact.returned_to_buyer, CAP - product);
    assert_eq!(f.balance(&f.seller), product);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.pact.get_pact(&other_pact).state, PactState::Funded);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );
}

/// A usage voucher only settles the pact, unit count and meter key it was signed for: random or
/// corrupted signatures, another pact's voucher, a different unit count (including a decreasing
/// one) and a foreign key never settle; the untouched voucher still does.
#[test]
fn fuzz_usage_voucher_binds_pact_key_and_units() {
    for seed in seed_lines("fuzz_usage_voucher_binds_pact_key_and_units", 5) {
        let sig = [seed[0] as u8; 32];
        check_usage(
            sig,
            seed[1] as u32,
            seed[2] as u32,
            seed[3] as u8,
            seed[4] as u8,
        );
    }

    bolero::check!()
        .with_type::<([u8; 32], u32, u32, u8, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(sig_lo, signed_raw, other_raw, byte_idx, key_seed)| {
            check_usage(sig_lo, signed_raw, other_raw, byte_idx, key_seed);
        });
}

fn check_deadlines(verdict_raw: u32, settle_raw: u32, jump: u32, raw: bool) {
    let f = Fixture::new();
    let now = f.now();
    let mut params = f.params(1);
    if raw {
        params.verdict_deadline = verdict_raw;
        params.settle_deadline = settle_raw;
    } else {
        params.verdict_deadline = now.saturating_add(1 + verdict_raw % MAX_JUMP);
        params.settle_deadline = params
            .verdict_deadline
            .saturating_add(settle_raw % MAX_JUMP);
    }

    let opened = f.pact.try_open(&params);
    assert!(!matches!(opened, Err(Err(_))), "open trapped: {:?}", opened);
    let Ok(Ok(pact_id)) = opened else {
        assert_eq!(opened, Err(Ok(Error::BadDeadlines)));
        return;
    };

    let pact = f.pact.get_pact(&pact_id);
    let horizon = (pact.settle_deadline - now + GRACE_LEDGERS - 1).min(MAX_JUMP);
    f.advance_to(now + jump % (horizon + 1));

    let settled = f.pact.try_settle(&pact_id, &CAP);
    assert!(!matches!(settled, Err(Err(_))), "settle trapped");
    let released = f.pact.try_release(&pact_id);
    assert!(!matches!(released, Err(Err(_))), "release trapped");
    let extended = f.pact.try_extend_pact_ttl(&pact_id);
    assert!(!matches!(extended, Err(Err(_))), "extend trapped");
}

/// Deadline arithmetic never traps: every call returns a value or a contract error.
#[test]
fn fuzz_deadlines_never_trap() {
    for seed in seed_lines("fuzz_deadlines_never_trap", 4) {
        assert!(seed[3] == 0 || seed[3] == 1, "raw flag must be 0 or 1");
        check_deadlines(
            seed[0] as u32,
            seed[1] as u32,
            seed[2] as u32,
            seed[3] != 0,
        );
    }

    bolero::check!()
        .with_type::<(u32, u32, u32, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(verdict_raw, settle_raw, jump, raw)| {
            check_deadlines(verdict_raw, settle_raw, jump, raw);
        });
}

/// Malformed seed lines are rejected, so a corrupted committed seed cannot be skipped silently.
#[test]
fn fuzz_seed_parser_rejects_malformed_inputs() {
    assert!(parse_seed("1,2,3", 3).is_ok());
    assert!(parse_seed("-1,-2,3", 3).is_ok());
    for bad in [
        "",
        "1,2",
        "1,2,3,4",
        "1,x,3",
        "+1,2,3",
        "1,,3",
        " 1,2,3",
        "1,2,3 ",
        "-",
        "1.0,2,3",
        "1;2;3",
        "#! /bin/sh",
        "999999999999999999999999999999999999999999",
    ] {
        assert!(
            parse_seed(bad, 3).is_err(),
            "malformed seed was accepted: {bad:?}"
        );
    }
    assert!(parse_seed("1,2,3", 2).is_err());
    assert!(parse_seed(&"9".repeat(200), 1).is_err());
    assert!(parse_seed("1,\u{0},3", 3).is_err());
    assert!(read_seed_lines(Path::new("/nonexistent/fuzz/corpus"), 1).is_err());
}

/// The seed script is idempotent and fails closed on bad arguments, a bad output path and a
/// drifted corpus. Every generated seed is plain ASCII text and the corpus stays under 4 KiB.
#[test]
fn fuzz_seed_corpus_script_is_idempotent_and_fails_closed() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/seed_fuzz_corpus.sh");
    let tmp = std::env::temp_dir().join(format!("pactwright-fuzz-seeds-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).expect("temp dir");
    let out = tmp.join("corpus");

    let run = |args: &[&str]| Command::new("bash").arg(script).args(args).status();
    let snapshot = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            for entry in fs::read_dir(&current).expect("read corpus dir") {
                let path = entry.expect("corpus entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let name = format!(
                        "{}",
                        path.strip_prefix(dir).expect("relative").display()
                    );
                    files.push((name, fs::read(&path).expect("read seed")));
                }
            }
        }
        files.sort();
        files
    };

    // Valid run, then the same run again: identical bytes.
    assert!(run(&["--out", out.to_str().unwrap()]).expect("run script").success());
    let first = snapshot(&out);
    assert!(!first.is_empty());
    assert!(run(&["--out", out.to_str().unwrap()]).expect("rerun script").success());
    assert_eq!(snapshot(&out), first, "seed script is not idempotent");
    assert!(run(&["--check", "--out", out.to_str().unwrap()])
        .expect("check script")
        .success());

    let total: usize = first.iter().map(|(_, bytes)| bytes.len()).sum();
    assert!(total > 0 && total < MAX_CORPUS_BYTES, "corpus is {total} bytes");
    for (name, bytes) in &first {
        assert!(!bytes.is_empty());
        assert!(
            bytes
                .iter()
                .all(|b| *b == b'\n' || (0x20..=0x7e).contains(b)),
            "seed {name} is not plain ASCII text"
        );
        assert!(!bytes.starts_with(b"#!"), "seed {name} has a script header");
    }

    // Negative/failure modes: unknown flags, a missing value and a file as the output path.
    assert!(!run(&["--bogus"]).expect("run script").success());
    assert!(!run(&["--out"]).expect("run script").success());
    let not_dir = tmp.join("not-a-dir");
    fs::write(&not_dir, b"x").expect("write file");
    assert!(!run(&["--out", not_dir.to_str().unwrap()])
        .expect("run script")
        .success());
    assert_eq!(fs::read(&not_dir).expect("unchanged file"), b"x");

    // A drifted or corrupted committed seed makes --check fail closed.
    let seed_file = out
        .join("fuzz_receipt_leaf")
        .join("paid.txt");
    fs::write(&seed_file, b"tampered\n").expect("tamper seed");
    assert!(!run(&["--check", "--out", out.to_str().unwrap()])
        .expect("check script")
        .success());

    let _ = fs::remove_dir_all(&tmp);
}
