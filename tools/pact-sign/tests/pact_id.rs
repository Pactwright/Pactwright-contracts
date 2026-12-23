//! `pact-sign compute-pact-id` against `test-vectors/pact_id.json` and `test-vectors/nonce.json`,
//! plus the inputs it must refuse.

mod support;

use serde_json::Value;
use support::{assert_exit, cases, run};

const CONTRACT: &str = "CACAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAINCW";
const ACCOUNT: &str = "GCFIRY65OQE7DFP5KLNS2PF2LVZMUZYJX4OZIEQ36N2IQANUB5XVYOJR";
const OTHER_ACCOUNT: &str = "GCATS5YOVB6ROX2WUNKGNQ2MP3GMXDMKSG2O4N5CLX3A6W4PZGZZI55U";
const OTHER_CONTRACT: &str = "CABQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGCK3";
const HASH: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn json(args: &[&str]) -> Value {
    let mut full = vec!["compute-pact-id"];
    full.extend_from_slice(args);
    full.push("--json");
    let output = run(&full);
    assert_exit(&output, 0, &format!("{args:?}"));
    serde_json::from_slice(&output.stdout).expect("stdout is JSON")
}

fn refused(args: &[&str], needle: &str) {
    let mut full = vec!["compute-pact-id"];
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

#[test]
fn every_pact_id_vector_matches() {
    let vectors = cases("pact_id");
    assert_eq!(vectors.len(), 3);
    for case in vectors {
        let out = json(&[
            "--contract",
            &case.input("contract"),
            "--buyer",
            &case.input("buyer"),
            "--seller",
            &case.input("seller"),
            "--nonce",
            &case.input("nonce"),
            "--condition-hash",
            &case.input("condition_hash"),
        ]);
        let name = case.get("name");
        assert_eq!(out["pact_id"], case.get("output").as_str(), "{name}");
        assert_eq!(out["preimage"], case.get("preimage").as_str(), "{name}");
        assert_eq!(out["nonce"], case.input("nonce").as_str(), "{name}");

        // The XDR inputs, concatenated in formula order, are exactly the preimage.
        let inputs = &out["xdr_inputs"];
        let joined: String = [
            "contract",
            "buyer",
            "seller",
            "nonce_u64_be",
            "condition_hash",
        ]
        .iter()
        .map(|key| inputs[key].as_str().unwrap())
        .collect();
        assert_eq!(joined, case.get("preimage"), "{name}");
    }
}

#[test]
fn every_nonce_vector_matches_and_feeds_the_same_pact_id() {
    let vectors = cases("nonce");
    assert_eq!(vectors.len(), 3);
    for case in vectors {
        let key = case.input("idempotency_key");
        let base = [
            "--contract",
            CONTRACT,
            "--buyer",
            ACCOUNT,
            "--seller",
            OTHER_ACCOUNT,
            "--condition-hash",
            HASH,
        ];
        let mut with_key = base.to_vec();
        with_key.extend(["--idempotency-key", key.as_str()]);
        let from_key = json(&with_key);
        assert_eq!(
            from_key["nonce"],
            case.get("output").as_str(),
            "key {key:?}"
        );
        assert_eq!(from_key["idempotency_key"], key.as_str());

        let nonce = case.get("output");
        let mut with_nonce = base.to_vec();
        with_nonce.extend(["--nonce", nonce.as_str()]);
        let from_nonce = json(&with_nonce);
        assert_eq!(from_key["pact_id"], from_nonce["pact_id"], "key {key:?}");
        assert_eq!(from_nonce["idempotency_key"], Value::Null);
    }
}

#[test]
fn text_output_prints_nonce_condition_and_pact_id() {
    let case = &cases("pact_id")[0];
    let output = run(&[
        "compute-pact-id",
        "--contract",
        CONTRACT,
        "--buyer",
        ACCOUNT,
        "--seller",
        OTHER_ACCOUNT,
        "--nonce=0",
        "--condition-hash",
        HASH,
    ]);
    assert_exit(&output, 0, "text output");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{stdout}");
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["nonce:", "0"]
    );
    assert_eq!(
        lines[1].split_whitespace().collect::<Vec<_>>(),
        ["condition_hash:", HASH]
    );
    assert_eq!(
        lines[2].split_whitespace().collect::<Vec<_>>(),
        ["pact_id:", case.get("output").as_str()]
    );
}

#[test]
fn accounts_and_contracts_are_both_accepted_as_parties() {
    let ids: Vec<Value> = [
        (ACCOUNT, OTHER_ACCOUNT),
        (ACCOUNT, OTHER_CONTRACT),
        (OTHER_CONTRACT, ACCOUNT),
        (OTHER_CONTRACT, CONTRACT),
    ]
    .iter()
    .map(|(buyer, seller)| {
        json(&[
            "--contract",
            CONTRACT,
            "--buyer",
            buyer,
            "--seller",
            seller,
            "--nonce",
            "7",
            "--condition-hash",
            HASH,
        ])["pact_id"]
            .clone()
    })
    .collect();
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            assert_ne!(a, b, "two different party pairs gave the same pact_id");
        }
    }
}

#[test]
fn a_bad_checksum_is_rejected() {
    // Change the last character, which carries the CRC16 checksum.
    let mut broken = ACCOUNT.to_string();
    let last = broken.pop().unwrap();
    broken.push(if last == 'R' { 'S' } else { 'R' });
    refused(
        &[
            "--contract",
            CONTRACT,
            "--buyer",
            &broken,
            "--seller",
            OTHER_ACCOUNT,
            "--nonce",
            "0",
            "--condition-hash",
            HASH,
        ],
        "--buyer",
    );
    refused(
        &[
            "--contract",
            CONTRACT,
            "--buyer",
            ACCOUNT,
            "--seller",
            "not-an-address",
            "--nonce",
            "0",
            "--condition-hash",
            HASH,
        ],
        "not a valid Stellar address",
    );
}

#[test]
fn the_pact_contract_must_be_a_contract() {
    refused(
        &[
            "--contract",
            ACCOUNT,
            "--buyer",
            ACCOUNT,
            "--seller",
            OTHER_ACCOUNT,
            "--nonce",
            "0",
            "--condition-hash",
            HASH,
        ],
        "--contract: expected a C... contract address",
    );
}

#[test]
fn a_secret_seed_is_not_an_address() {
    let seed = stellar_strkey::Unredacted(&stellar_strkey::ed25519::PrivateKey([9; 32]))
        .to_string()
        .as_str()
        .to_owned();
    refused(
        &[
            "--contract",
            CONTRACT,
            "--buyer",
            &seed,
            "--seller",
            OTHER_ACCOUNT,
            "--nonce",
            "0",
            "--condition-hash",
            HASH,
        ],
        "this is a secret seed, not an address",
    );
    let output = run(&[
        "compute-pact-id",
        "--contract",
        CONTRACT,
        "--buyer",
        &seed,
        "--seller",
        OTHER_ACCOUNT,
        "--nonce",
        "0",
        "--condition-hash",
        HASH,
    ]);
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains(&seed),
        "seed echoed"
    );
}

#[test]
fn other_strkey_kinds_are_not_parties() {
    let hash_x = stellar_strkey::Strkey::HashX(stellar_strkey::HashX([7; 32]))
        .to_string()
        .as_str()
        .to_owned();
    refused(
        &[
            "--contract",
            CONTRACT,
            "--buyer",
            &hash_x,
            "--seller",
            OTHER_ACCOUNT,
            "--nonce",
            "0",
            "--condition-hash",
            HASH,
        ],
        "got another kind of strkey",
    );
}

#[test]
fn nonce_input_must_be_exactly_one_unsigned_u64() {
    let base = [
        "--contract",
        CONTRACT,
        "--buyer",
        ACCOUNT,
        "--seller",
        OTHER_ACCOUNT,
        "--condition-hash",
        HASH,
    ];
    fn with<'a>(base: &[&'a str], extra: &[&'a str]) -> Vec<&'a str> {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        args
    }
    refused(&base, "missing --idempotency-key or --nonce");
    refused(
        &with(&base, &["--nonce", "1", "--idempotency-key", "k"]),
        "not both",
    );
    for bad in ["-1", "+1", "1.5", "abc", "", " 1", "18446744073709551616"] {
        refused(&with(&base, &["--nonce", bad]), "--nonce");
    }
}

#[test]
fn malformed_flags_and_hashes_fail_closed() {
    let full = [
        "--contract",
        CONTRACT,
        "--buyer",
        ACCOUNT,
        "--seller",
        OTHER_ACCOUNT,
        "--nonce",
        "0",
    ];
    refused(&full, "missing --condition-hash");
    let mut short = full.to_vec();
    short.extend(["--condition-hash", "abcd"]);
    refused(&short, "--condition-hash");
    let zz = "zz".repeat(32);
    let mut not_hex = full.to_vec();
    not_hex.extend(["--condition-hash", zz.as_str()]);
    refused(&not_hex, "--condition-hash");
    let mut unknown = full.to_vec();
    unknown.extend(["--condition-hash", HASH, "--network", "testnet"]);
    refused(&unknown, "unknown flag --network");
    let mut twice = full.to_vec();
    twice.extend(["--condition-hash", HASH, "--buyer", ACCOUNT]);
    refused(&twice, "--buyer given more than once");
    refused(&["--buyer"], "--buyer requires a value");
}
