// docs/HASHING_SPEC.md must name every file in `test-vectors/`, so a vector cannot land without
// an integrator-facing byte layout (issue #187, ROADMAP XC-28).
use super::std;
use std::{format, fs, path::Path, string::String, vec, vec::Vec};

fn vectors_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors")
}

fn spec_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/HASHING_SPEC.md")
}

fn vector_files(dir: &Path) -> Result<Vec<String>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| format!("{e}"))?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| format!("non-UTF-8 file name: {}", path.display()))?;
            names.push(String::from(name));
        }
    }
    names.sort();
    if names.is_empty() {
        return Err(format!("no .json vector files in {}", dir.display()));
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

fn check_spec(spec: &str, files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Err(String::from("no vector files to check"));
    }
    let missing = missing_from_spec(spec, files);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "docs/HASHING_SPEC.md does not describe: {}",
            missing.join(", ")
        ))
    }
}

#[test]
fn hashing_spec_mentions_every_vector_file() {
    let files = vector_files(&vectors_dir()).unwrap();
    let spec = fs::read_to_string(spec_path()).unwrap();
    check_spec(&spec, &files).unwrap();
    assert!(
        files.len() >= 7,
        "expected at least the seven hash vectors, found {files:?}"
    );
}

#[test]
fn missing_vector_in_the_spec_fails_closed() {
    let files = vec![String::from("nonce.json"), String::from("merkle.json")];
    let one_missing = check_spec("nonce.json", &files).unwrap_err();
    assert!(one_missing.contains("merkle.json"), "{one_missing}");
    assert!(!one_missing.contains("nonce.json"), "{one_missing}");
    let two_missing = check_spec("", &files).unwrap_err();
    assert!(
        two_missing.contains("nonce.json, merkle.json"),
        "{two_missing}"
    );
    assert!(check_spec("nonce.json and merkle.json", &files).is_ok());
    let empty = check_spec("anything", &[]).unwrap_err();
    assert!(empty.contains("no vector files"), "{empty}");
}

#[test]
fn vector_directory_without_vectors_fails_closed() {
    let dir = vectors_dir().join("does-not-exist");
    let error = vector_files(&dir).unwrap_err();
    assert!(error.contains("does-not-exist"), "{error}");
}

#[test]
fn vectors_readme_links_the_spec() {
    let readme = fs::read_to_string(vectors_dir().join("README.md")).unwrap();
    assert!(
        readme.contains("docs/HASHING_SPEC.md"),
        "test-vectors/README.md lost the spec link"
    );
}
