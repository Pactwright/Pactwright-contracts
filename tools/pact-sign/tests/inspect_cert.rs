//! #161: `pact-sign inspect-cert` summarizes a Studio certificate, recomputes its receipt leaf and,
//! when anchored, checks its Merkle proof, all offline.
//!
//! Certificates are built from `test-vectors/receipt_leaf.json` ("settled, partial") so the leaf is
//! the one the contract's `hashing::receipt_leaf` produces, in the shape Studio serves
//! (`CertificateResponse` in `pactwright-studio/apps/web/lib/certificates.ts`).

use std::{fs, path::PathBuf, process::Output};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod support;

use support::{assert_exit, run};

fn vector() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-vectors/receipt_leaf.json"
    );
    let vectors: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    vectors["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "settled, partial")
        .unwrap()
        .clone()
}

fn hash_pair(a: &str, b: &str) -> String {
    let (a, b) = (hex::decode(a).unwrap(), hex::decode(b).unwrap());
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    hex::encode(Sha256::digest([lo, hi].concat()))
}

const SIBLING: &str = "0202020202020202020202020202020202020202020202020202020202020202";

/// A pending certificate as Studio serves it, before its batch is anchored.
fn pending() -> Value {
    let case = vector();
    let input = &case["input"];
    json!({
        "pactId": input["pact_id"],
        "transition": "settled",
        "toSeller": "0.7500000",
        "toBuyer": "0.2500000",
        "envelopeHash": input["envelope_hash"],
        "leaf": case["output"],
        "leafInput": {
            "transition": "settled",
            "toSellerStroops": input["to_seller"],
            "toBuyerStroops": input["to_buyer"],
            "envelopeHash": input["envelope_hash"],
            "ledger": input["ledger"],
        },
        "status": "pending",
        "receiptAnchor": "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "txs": [],
    })
}

/// The same receipt after anchoring in a two-leaf batch.
fn anchored() -> Value {
    let mut cert = pending();
    let leaf = cert["leaf"].as_str().unwrap().to_string();
    cert["status"] = json!("anchored");
    cert["proof"] = json!([SIBLING]);
    cert["root"] = json!(hash_pair(&leaf, SIBLING));
    cert["batchId"] = json!(12);
    cert
}

fn write(name: &str, cert: &Value) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "pact-sign-inspect-{}-{name}.json",
        std::process::id()
    ));
    fs::write(&path, cert.to_string()).unwrap();
    path
}

fn inspect(name: &str, cert: &Value, json: bool) -> Output {
    let path = write(name, cert);
    let mut args = vec!["inspect-cert", path.to_str().unwrap()];
    if json {
        args.push("--json");
    }
    let out = run(&args);
    fs::remove_file(path).unwrap();
    out
}

fn report(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).expect("--json prints one JSON object on stdout")
}

#[test]
fn pending_certificate_reports_not_anchored_and_still_checks_the_leaf() {
    let out = inspect("pending", &pending(), false);
    assert_exit(&out, 0, "pending");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("status:     pending"), "{text}");
    assert!(
        text.contains("to_seller:  0.7500000 (7500000 stroops)"),
        "{text}"
    );
    assert!(
        text.contains("to_buyer:   0.2500000 (2500000 stroops)"),
        "{text}"
    );
    assert!(text.contains("(recomputed, matches)"), "{text}");
    assert!(text.contains("merkle:     not anchored yet"), "{text}");
    assert!(text.contains("result:     valid"), "{text}");

    let json = report(&inspect("pending-json", &pending(), true));
    assert_eq!(json["ok"], true);
    assert_eq!(json["anchored"], false);
    assert_eq!(json["leaf_match"], true);
    assert_eq!(json["merkle_valid"], Value::Null);
    assert_eq!(json["leaf_recomputed"], vector()["output"]);
}

#[test]
fn anchored_certificate_with_a_valid_proof_passes() {
    let cert = anchored();
    let out = inspect("anchored", &cert, true);
    assert_exit(&out, 0, "anchored");
    assert!(out.stderr.is_empty());
    let json = report(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["anchored"], true);
    assert_eq!(json["merkle_valid"], true);
    assert_eq!(json["leaf_match"], true);
    assert_eq!(json["root"], cert["root"]);
    assert_eq!(json["to_seller_stroops"], "7500000");
    assert_eq!(json["batch_id"], 12);
    assert_eq!(json["problems"], json!([]));
    // No shardId in, none required: ReceiptAnchor v0.2.0 has no shards.
    assert!(cert.get("shardId").is_none());
}

#[test]
fn tampered_to_seller_fails_with_exit_two() {
    // Edit the stroop amount the leaf commits to: the recomputed leaf no longer matches.
    let mut cert = anchored();
    cert["leafInput"]["toSellerStroops"] = json!("8500000");
    cert["toSeller"] = json!("0.8500000");
    let out = inspect("tampered-stroops", &cert, true);
    assert_exit(&out, 2, "tampered leafInput.toSellerStroops");
    let json = report(&out);
    assert_eq!(json["ok"], false);
    assert_eq!(json["leaf_match"], false);
    let stderr: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(stderr["code"], "verify");

    // Edit only the display amount: the leaf still matches, the amount check catches it.
    let mut cert = anchored();
    cert["toSeller"] = json!("0.8500000");
    let out = inspect("tampered-display", &cert, false);
    assert_exit(&out, 2, "tampered toSeller");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("toSeller 0.8500000 is 8500000 stroops"),
        "{stderr}"
    );

    // A pending certificate is caught the same way.
    let mut cert = pending();
    cert["leafInput"]["toSellerStroops"] = json!("7500001");
    assert_exit(
        &inspect("tampered-pending", &cert, false),
        2,
        "tampered pending",
    );
}

#[test]
fn tampered_leaf_root_or_proof_fails_with_exit_two() {
    let mut cert = anchored();
    cert["root"] = json!("ff".repeat(32));
    assert_exit(&inspect("bad-root", &cert, false), 2, "wrong root");

    let mut cert = anchored();
    cert["proof"] = json!(["03".repeat(32)]);
    assert_exit(&inspect("bad-proof", &cert, false), 2, "wrong sibling");

    // A swapped leaf breaks both the leaf recomputation and the proof.
    let mut cert = anchored();
    cert["leaf"] = json!("aa".repeat(32));
    let json = report(&inspect("bad-leaf", &cert, true));
    assert_eq!(json["leaf_match"], false);
    assert_eq!(json["merkle_valid"], false);

    let mut cert = anchored();
    cert.as_object_mut().unwrap().remove("proof");
    assert_exit(
        &inspect("no-proof", &cert, false),
        2,
        "anchored without proof",
    );

    let mut cert = anchored();
    cert["transition"] = json!("released");
    assert_exit(
        &inspect("transition", &cert, false),
        2,
        "transition disagrees",
    );
}

#[test]
fn malformed_certificates_fail_closed_with_exit_one() {
    let mut no_leaf = pending();
    no_leaf.as_object_mut().unwrap().remove("leaf");
    let mut bad_status = pending();
    bad_status["status"] = json!("confirmed");
    let mut bad_hex = pending();
    bad_hex["pactId"] = json!("zz".repeat(32));
    let mut negative = pending();
    negative["leafInput"]["toBuyerStroops"] = json!("-1");
    let mut bad_transition = pending();
    bad_transition["leafInput"]["transition"] = json!("minted");
    let mut eight_decimals = pending();
    eight_decimals["toSeller"] = json!("0.75000000");
    for (name, cert) in [
        ("no-leaf", no_leaf),
        ("bad-status", bad_status),
        ("bad-hex", bad_hex),
        ("negative", negative),
        ("bad-transition", bad_transition),
        ("eight-decimals", eight_decimals),
        ("array", json!([1, 2])),
    ] {
        assert_exit(&inspect(name, &cert, false), 1, name);
    }

    let path = std::env::temp_dir().join(format!(
        "pact-sign-inspect-{}-junk.json",
        std::process::id()
    ));
    fs::write(&path, "{ not json").unwrap();
    assert_exit(
        &run(&["inspect-cert", path.to_str().unwrap()]),
        1,
        "invalid JSON",
    );
    fs::write(&path, " ".repeat(256 * 1024 + 1)).unwrap();
    assert_exit(
        &run(&["inspect-cert", path.to_str().unwrap()]),
        1,
        "oversized",
    );
    fs::remove_file(path).unwrap();

    assert_exit(&run(&["inspect-cert", "a.json", "b.json"]), 1, "two files");
}

#[test]
fn leaf_inputs_absent_are_reported_not_invented() {
    let mut cert = pending();
    cert.as_object_mut().unwrap().remove("leafInput");
    let json = report(&inspect("no-input", &cert, true));
    assert_eq!(json["ok"], true);
    assert_eq!(json["leaf_recomputed"], Value::Null);
    assert_eq!(json["notes"], json!(["no leafInput: leaf not recomputed"]));

    let mut cert = pending();
    cert["leafInput"]["ledger"] = Value::Null;
    let json = report(&inspect("null-ledger", &cert, true));
    assert_eq!(json["leaf_match"], Value::Null);
}

#[test]
fn snake_case_and_wrapped_certificates_are_accepted() {
    let case = vector();
    let input = &case["input"];
    let cert = json!({ "certificate": {
        "pact_id": input["pact_id"],
        "leaf": case["output"],
        "status": "pending",
        "to_seller": "0.75",
        "leaf_input": {
            "transition": "2",
            "to_seller_stroops": input["to_seller"],
            "to_buyer_stroops": input["to_buyer"],
            "envelope_hash": input["envelope_hash"],
            "ledger": input["ledger"],
        },
    }});
    let json = report(&inspect("snake", &cert, true));
    assert_eq!(json["leaf_match"], true, "{json}");
}

#[test]
fn certificate_can_be_read_from_stdin() {
    use std::io::Write;
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["inspect-cert", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(anchored().to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_exit(&out, 0, "stdin");
    assert!(String::from_utf8_lossy(&out.stdout).contains("merkle:     valid"));
}
