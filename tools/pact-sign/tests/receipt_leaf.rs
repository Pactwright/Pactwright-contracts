//! `pact-sign compute-receipt-leaf` against `test-vectors/receipt_leaf.json`, plus the inputs it
//! must refuse.

mod support;

use serde_json::Value;
use support::{assert_exit, cases, run};

const PACT: &str = "0101010101010101010101010101010101010101010101010101010101010101";
const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn vector_inputs() -> Vec<(String, Value, String)> {
    cases("receipt_leaf")
        .iter()
        .map(|case| {
            let parsed: Value = serde_json::from_str(case.raw()).unwrap();
            (
                case.get("name"),
                parsed["input"].clone(),
                case.get("output"),
            )
        })
        .collect()
}

fn name_of(code: u64) -> &'static str {
    ["", "paid", "settled", "released", "refunded"][code as usize]
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn flag_args(input: &Value, transition: &str) -> Vec<String> {
    let mut args = vec![
        "compute-receipt-leaf".to_string(),
        "--pact-id".into(),
        text(&input["pact_id"]),
        "--transition".into(),
        transition.to_string(),
        "--to-seller".into(),
        text(&input["to_seller"]),
        "--to-buyer".into(),
        text(&input["to_buyer"]),
        "--ledger".into(),
        text(&input["ledger"]),
    ];
    if let Value::String(hash) = &input["envelope_hash"] {
        args.extend(["--envelope-hash".to_string(), hash.clone()]);
    }
    args
}

fn leaf(args: &[String]) -> String {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = run(&refs);
    assert_exit(&output, 0, &format!("{args:?}"));
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn refused(args: &[&str], needle: &str) {
    let mut full = vec!["compute-receipt-leaf"];
    full.extend_from_slice(args);
    let output = run(&full);
    assert_exit(&output, 1, &format!("{args:?}"));
    assert!(output.stdout.is_empty(), "{args:?} printed to stdout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(needle),
        "{args:?}: stderr {stderr:?} lacks {needle:?}"
    );
}

fn base(transition: &str, to_seller: &str, to_buyer: &str, ledger: &str) -> Vec<String> {
    [
        "compute-receipt-leaf",
        "--pact-id",
        PACT,
        "--transition",
        transition,
        "--to-seller",
        to_seller,
        "--to-buyer",
        to_buyer,
        "--ledger",
        ledger,
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

#[test]
fn all_four_transitions_match_the_vectors_by_name_and_code() {
    let vectors = vector_inputs();
    assert_eq!(vectors.len(), 4);
    let mut seen = Vec::new();
    for (name, input, expected) in vectors {
        let code = input["transition"].as_u64().unwrap();
        seen.push(name_of(code));
        assert_eq!(
            leaf(&flag_args(&input, name_of(code))),
            expected,
            "{name} by name"
        );
        assert_eq!(
            leaf(&flag_args(&input, &code.to_string())),
            expected,
            "{name} by code"
        );
        let upper = name_of(code).to_ascii_uppercase();
        assert_eq!(
            leaf(&flag_args(&input, &upper)),
            expected,
            "{name} upper case"
        );
    }
    seen.sort_unstable();
    assert_eq!(seen, ["paid", "refunded", "released", "settled"]);
}

#[test]
fn json_input_takes_a_vector_case_or_its_input_object() {
    for case in cases("receipt_leaf") {
        let parsed: Value = serde_json::from_str(case.raw()).unwrap();
        let input = parsed["input"].to_string();
        let output = case.get("output");
        let name = case.get("name");
        assert_eq!(
            leaf(&["compute-receipt-leaf".into(), "--input".into(), input]),
            output,
            "{name} input object"
        );
        assert_eq!(
            leaf(&[
                "compute-receipt-leaf".into(),
                "--input".into(),
                case.raw().to_string()
            ]),
            output,
            "{name} whole case"
        );
    }
}

#[test]
fn json_output_reports_every_field() {
    let (_, input, expected) = vector_inputs().remove(1);
    let mut args = flag_args(&input, "settled");
    args.push("--json".into());
    let out: Value = serde_json::from_str(&leaf(&args)).unwrap();
    assert_eq!(out["leaf"], expected.as_str());
    assert_eq!(out["transition"], "settled");
    assert_eq!(out["transition_code"], 2);
    assert_eq!(out["to_seller"], "7500000");
    assert_eq!(out["to_buyer"], "2500000");
    assert_eq!(out["envelope_hash"], input["envelope_hash"]);
    assert_eq!(out["ledger"], 600);
}

#[test]
fn an_omitted_envelope_hash_is_32_zero_bytes() {
    // "paid (M0)" has no envelope hash in the vectors.
    let (_, input, expected) = vector_inputs().remove(0);
    assert_eq!(input["envelope_hash"], Value::Null);
    let mut explicit = flag_args(&input, "paid");
    explicit.extend(["--envelope-hash".into(), ZEROS.into()]);
    assert_eq!(leaf(&explicit), expected);

    let mut json_args = flag_args(&input, "paid");
    json_args.push("--json".into());
    let out: Value = serde_json::from_str(&leaf(&json_args)).unwrap();
    assert_eq!(out["envelope_hash"], Value::Null);
}

#[test]
fn every_field_reaches_the_hash() {
    let reference = leaf(&base("paid", "10000000", "0", "500"));
    let variants = [
        base("settled", "10000000", "0", "500"),
        base("paid", "10000001", "0", "500"),
        base("paid", "10000000", "1", "500"),
        base("paid", "10000000", "0", "501"),
        base("paid", "0", "10000000", "500"),
    ];
    for variant in variants {
        assert_ne!(leaf(&variant), reference, "{variant:?}");
    }
    let mut with_envelope = base("paid", "10000000", "0", "500");
    with_envelope.extend(["--envelope-hash".into(), "01".repeat(32)]);
    assert_ne!(leaf(&with_envelope), reference);
}

#[test]
fn the_largest_amounts_and_ledger_are_accepted() {
    let max = i128::MAX.to_string();
    let output = leaf(&base("released", &max, &max, &u32::MAX.to_string()));
    assert_eq!(output.len(), 64);
}

#[test]
fn unknown_transitions_are_rejected() {
    for bad in ["opened", "funded", "0", "5", "", "paid "] {
        let args = base(bad, "1", "0", "1");
        let refs: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        if bad == "paid " {
            // Surrounding space is trimmed, so this one is accepted.
            assert_exit(
                &run(&args.iter().map(String::as_str).collect::<Vec<_>>()),
                0,
                bad,
            );
            continue;
        }
        refused(&refs, "transition");
    }
}

#[test]
fn negative_and_malformed_amounts_are_rejected() {
    let cases = [
        ("-1", "0", "--to-seller: stroop amounts cannot be negative"),
        ("0", "-5", "--to-buyer: stroop amounts cannot be negative"),
        ("1.5", "0", "--to-seller"),
        ("+1", "0", "--to-seller"),
        ("1e3", "0", "--to-seller"),
        ("", "0", "--to-seller"),
        (
            "170141183460469231731687303715884105728",
            "0",
            "does not fit in an i128",
        ),
    ];
    for (seller, buyer, needle) in cases {
        let args = base("paid", seller, buyer, "1");
        let refs: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        refused(&refs, needle);
    }
}

#[test]
fn malformed_ledgers_and_hashes_are_rejected() {
    for bad in ["-1", "4294967296", "x", ""] {
        let args = base("paid", "1", "0", bad);
        let refs: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        refused(&refs, "--ledger");
    }
    let mut short = base("paid", "1", "0", "1");
    short.extend(["--envelope-hash".into(), "00".repeat(31)]);
    let refs: Vec<&str> = short[1..].iter().map(String::as_str).collect();
    refused(&refs, "--envelope-hash");
    refused(
        &[
            "--pact-id",
            "zz",
            "--transition",
            "paid",
            "--to-seller",
            "1",
            "--to-buyer",
            "0",
            "--ledger",
            "1",
        ],
        "--pact-id",
    );
}

#[test]
fn input_modes_and_flags_fail_closed() {
    refused(&["--transition", "paid"], "missing --pact-id");
    refused(&["--input", "{\"pact_id\":"], "--input: invalid JSON");
    refused(&["--input", "[1, 2]"], "--input: expected a JSON object");
    refused(
        &[
            "--input",
            &format!("{{\"pact_id\":\"{PACT}\",\"transition\":1}}"),
        ],
        "missing field `to_seller`",
    );
    refused(
        &[
            "--input",
            &format!(
                "{{\"pact_id\":\"{PACT}\",\"transition\":1,\"to_seller\":\"-1\",\"to_buyer\":\"0\",\"ledger\":1}}"
            ),
        ],
        "to_seller: stroop amounts cannot be negative",
    );
    refused(
        &["--input", "{}", "--ledger", "1"],
        "cannot be combined with --ledger",
    );
    let output = run(&[
        "compute-receipt-leaf",
        "--input",
        "@/nonexistent/receipt.json",
    ]);
    assert_exit(&output, 3, "unreadable input");
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot read"));
    refused(&["--amount", "1"], "unknown flag --amount");
}
