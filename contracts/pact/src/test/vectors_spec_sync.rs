//! Keeps `docs/HASHING_SPEC.md` in sync with `test-vectors/` (ROADMAP XC-26, #187).
//!
//! Every `test-vectors/*.json` file must be named in the spec, and `test-vectors/README.md`
//! must link to it. The helper functions return errors instead of panicking so the negative
//! tests can prove that an incomplete spec or an empty directory fails closed.

use super::*;
use std::{
    format, fs,
    path::{Path, PathBuf},
    string::{String, ToString},
    vec,
    vec::Vec,
};

const SPEC_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/HASHING_SPEC.md");
const VECTORS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors");
const README_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-vectors/README.md");

fn vector_filenames(dir: &Path) -> Result<Vec<String>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read an entry in {}: {e}", dir.display()))?;
        let path: PathBuf = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| format!("non-UTF-8 filename in {}", dir.display()))?
                .to_string();
            names.push(name);
        }
    }
    names.sort();
    if names.is_empty() {
        return Err(format!("no vector files found in {}", dir.display()));
    }
    Ok(names)
}

fn missing_from_spec(spec: &str, files: &[String]) -> Vec<String> {
    files
        .iter()
        .filter(|name| !spec.contains(name.as_str()))
        .cloned()
        .collect()
}

/// Every committed vector file is named in `docs/HASHING_SPEC.md`.
#[test]
fn hashing_spec_mentions_every_vector_file() {
    let files = vector_filenames(Path::new(VECTORS_DIR)).expect("test-vectors/ must contain files");
    let spec = fs::read_to_string(SPEC_PATH).expect("docs/HASHING_SPEC.md must exist");
    let missing = missing_from_spec(&spec, &files);
    assert!(
        missing.is_empty(),
        "docs/HASHING_SPEC.md does not document these vector files: {missing:?}; all files: {files:?}"
    );
}

/// A spec that omits a vector file fails closed and names exactly the missing file(s).
#[test]
fn missing_vector_in_the_spec_fails_closed() {
    let files = vec!["nonce.json".to_string(), "merkle.json".to_string()];

    let partial = "This spec documents nonce.json only.";
    assert_eq!(
        missing_from_spec(partial, &files),
        vec!["merkle.json".to_string()]
    );

    let empty = "";
    assert_eq!(
        missing_from_spec(empty, &files),
        vec!["nonce.json".to_string(), "merkle.json".to_string()]
    );

    let complete = "nonce.json and merkle.json are both documented.";
    assert!(missing_from_spec(complete, &files).is_empty());
}

/// A directory with no vector files is an error, not an empty pass; a missing directory too.
#[test]
fn vector_directory_without_vectors_fails_closed() {
    let missing = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/does-not-exist-vectors-dir"
    ));
    assert!(
        vector_filenames(missing).is_err(),
        "a missing directory must not pass as an empty vector set"
    );

    let empty_dir =
        std::env::temp_dir().join(format!("pactwright-empty-vectors-{}", std::process::id()));
    fs::create_dir_all(&empty_dir).expect("create temp dir");
    let result = vector_filenames(&empty_dir);
    let _ = fs::remove_dir_all(&empty_dir);
    assert!(
        result.is_err(),
        "a directory without *.json files must be rejected, got {result:?}"
    );
}

/// `test-vectors/README.md` keeps a link to the hashing spec.
#[test]
fn vectors_readme_links_the_spec() {
    let readme = fs::read_to_string(README_PATH).expect("test-vectors/README.md must exist");
    assert!(
        readme.contains("../docs/HASHING_SPEC.md"),
        "test-vectors/README.md must link to ../docs/HASHING_SPEC.md"
    );
}
