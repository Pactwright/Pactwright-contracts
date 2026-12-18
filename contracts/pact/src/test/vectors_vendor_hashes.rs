// Validate the shipped artifacts with the same SHA-256 host function as the contract.
use super::std;
use soroban_sdk::{Bytes, Env};
use std::{collections::BTreeSet, format, fs, path::Path, string::String};

fn verify(dir: &Path, manifest: &str) -> Result<(), String> {
    let env = Env::default();
    let mut listed = BTreeSet::new();
    for line in manifest.lines() {
        let (expected, name) = line
            .split_once("  ")
            .ok_or_else(|| format!("invalid entry: {line}"))?;
        if !name.ends_with(".wasm") || name.contains(['/', '\\']) || !listed.insert(name) {
            return Err(format!("invalid or repeated name: {name}"));
        }
        let bytes = fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
        let hash = env
            .crypto()
            .sha256(&Bytes::from_slice(&env, &bytes))
            .to_array();
        let mut actual = String::new();
        for b in hash {
            std::fmt::Write::write_fmt(&mut actual, format_args!("{b:02x}")).unwrap();
        }
        if expected != actual {
            return Err(format!("{name}: expected {expected}, got {actual}"));
        }
    }
    if listed.is_empty() {
        return Err(format!("empty manifest in {}", dir.display()));
    }
    for entry in fs::read_dir(dir).map_err(|e| format!("{e}"))? {
        let path = entry.map_err(|e| format!("{e}"))?.path();
        if path.extension().is_some_and(|ext| ext == "wasm")
            && !listed.iter().any(|name| dir.join(name) == path)
        {
            return Err(format!("unlisted artifact: {}", path.display()));
        }
    }
    Ok(())
}

#[test]
fn vendored_files_match_manifest() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wasm");
    let manifest = fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    verify(&dir, &manifest).unwrap();
}

#[test]
fn rejects_modified_missing_and_unlisted_artifacts() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wasm");
    let manifest = fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let first = manifest.lines().next().unwrap();
    let (hash, name) = first.split_once("  ").unwrap();
    let modified = manifest.replacen(hash, &"0".repeat(64), 1);
    assert!(verify(&dir, &modified).unwrap_err().contains("expected"));
    assert!(verify(&dir, &format!("{hash}  missing.wasm"))
        .unwrap_err()
        .contains("missing.wasm"));
    assert!(verify(&dir, manifest.replacen(first, "", 1).trim())
        .unwrap_err()
        .contains("unlisted"));
    assert!(
        verify(&dir, &format!("{}\n{hash}  {name}", manifest.trim_end()))
            .unwrap_err()
            .contains("repeated")
    );
}
