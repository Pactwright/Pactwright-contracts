//! `pact-sign diff-vectors <dir_a> <dir_b>`: field-level drift between two test-vector dirs (#165).
//!
//! Compares every top-level `*.json` file in both directories. Files are matched by name; inside
//! a file, cases are matched by `name` (or `id` when `name` is absent). JSON objects are compared
//! order-independently, so a key reorder or whitespace change is not reported as drift; a changed
//! value, an added/removed case or an added/removed file is. Exit codes: 0 identical, 1 malformed
//! input, 2 any difference, 3 a directory could not be read.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::envelope_hash::canonical_json;
use crate::error::CliError;

const USAGE: &str = "usage: pact-sign diff-vectors <dir_a> <dir_b>";

/// One difference between the two vector directories.
struct Difference {
    file: String,
    lines: Vec<String>,
}

fn json_files(dir: &Path) -> Result<BTreeMap<String, PathBuf>, CliError> {
    let entries = fs::read_dir(dir)
        .map_err(|e| CliError::io(format!("could not read directory `{}`: {e}", dir.display())))?;
    let mut files = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|e| {
            CliError::io(format!("could not read directory `{}`: {e}", dir.display()))
        })?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".json") {
            files.insert(name.to_string(), path);
        }
    }
    Ok(files)
}

fn read_json(file: &str, path: &Path) -> Result<Value, CliError> {
    let text = fs::read_to_string(path)
        .map_err(|e| CliError::io(format!("could not read `{}`: {e}", path.display())))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| CliError::usage(format!("invalid JSON in `{file}`: {e}")))?;
    if !value.is_object() {
        return Err(CliError::usage(format!(
            "`{file}` must contain a JSON object"
        )));
    }
    if value.get("cases").is_some_and(|cases| !cases.is_array()) {
        return Err(CliError::usage(format!(
            "`cases` in `{file}` must be an array"
        )));
    }
    Ok(value)
}

/// Case identifier: `name`, then `id`, then the positional index.
fn case_id(case: &Value, index: usize) -> String {
    for key in ["name", "id"] {
        if let Some(Value::String(id)) = case.get(key) {
            if !id.is_empty() {
                return id.clone();
            }
        }
        if let Some(Value::Number(id)) = case.get(key) {
            return id.to_string();
        }
    }
    format!("#{index}")
}

fn canon(value: &Value) -> String {
    canonical_json(value).unwrap_or_else(|_| value.to_string())
}

fn same(a: &Value, b: &Value) -> bool {
    canon(a) == canon(b)
}

fn render(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => canon(other),
    }
}

/// Field-level differences between two case objects.
fn field_diff(a: &Value, b: &Value, lines: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a_map), Value::Object(b_map)) => {
            let mut keys: Vec<&String> = a_map.keys().chain(b_map.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                match (a_map.get(key), b_map.get(key)) {
                    (Some(left), Some(right)) if same(left, right) => {}
                    (Some(left), Some(right)) => {
                        lines.push(format!(
                            "    {key}:\n      - {}\n      + {}",
                            render(left),
                            render(right)
                        ));
                    }
                    (Some(left), None) => {
                        lines.push(format!("    {key}: only in dir_a ({})", render(left)));
                    }
                    (None, Some(right)) => {
                        lines.push(format!("    {key}: only in dir_b ({})", render(right)));
                    }
                    (None, None) => {}
                }
            }
        }
        _ => lines.push(format!("    - {}\n    + {}", render(a), render(b))),
    }
}

fn diff_case_file(
    file: &str,
    a: &Value,
    b: &Value,
    a_label: &str,
    b_label: &str,
) -> Option<Difference> {
    let mut lines = Vec::new();
    // Top-level metadata other than `cases`.
    let empty = serde_json::Map::new();
    let a_top = a.as_object().unwrap_or(&empty);
    let b_top = b.as_object().unwrap_or(&empty);
    let mut top_keys: Vec<&String> = a_top
        .keys()
        .chain(b_top.keys())
        .filter(|key| key.as_str() != "cases")
        .collect();
    top_keys.sort();
    top_keys.dedup();
    for key in top_keys {
        match (a_top.get(key), b_top.get(key)) {
            (Some(left), Some(right)) if same(left, right) => {}
            (Some(left), Some(right)) => lines.push(format!(
                "  ~ {key}:\n      - {}\n      + {}",
                render(left),
                render(right)
            )),
            (Some(left), None) => {
                lines.push(format!("  - {key}: only in {a_label} ({})", render(left)))
            }
            (None, Some(right)) => {
                lines.push(format!("  + {key}: only in {b_label} ({})", render(right)))
            }
            (None, None) => {}
        }
    }

    let cases_of = |value: &Value| -> Vec<Value> {
        value
            .get("cases")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let a_cases = cases_of(a);
    let b_cases = cases_of(b);

    let index_cases = |cases: &[Value]| -> Result<BTreeMap<String, Value>, String> {
        let mut map = BTreeMap::new();
        for (index, case) in cases.iter().enumerate() {
            let id = case_id(case, index);
            if map.insert(id.clone(), case.clone()).is_some() {
                return Err(id);
            }
        }
        Ok(map)
    };
    let a_map = match index_cases(&a_cases) {
        Ok(map) => map,
        Err(id) => {
            return Some(Difference {
                file: file.to_string(),
                lines: vec![format!("  ! duplicate case id `{id}` in {a_label}")],
            })
        }
    };
    let b_map = match index_cases(&b_cases) {
        Ok(map) => map,
        Err(id) => {
            return Some(Difference {
                file: file.to_string(),
                lines: vec![format!("  ! duplicate case id `{id}` in {b_label}")],
            })
        }
    };

    for (id, left) in &a_map {
        match b_map.get(id) {
            None => lines.push(format!("  - case `{id}` only in {a_label}")),
            Some(right) if same(left, right) => {}
            Some(right) => {
                let mut detail = Vec::new();
                field_diff(left, right, &mut detail);
                lines.push(format!("  ~ case `{id}`:"));
                lines.extend(detail);
            }
        }
    }
    for id in b_map.keys() {
        if !a_map.contains_key(id) {
            lines.push(format!("  + case `{id}` only in {b_label}"));
        }
    }

    if lines.is_empty() {
        None
    } else {
        Some(Difference {
            file: file.to_string(),
            lines,
        })
    }
}

fn run_diff(a_dir: &Path, b_dir: &Path) -> Result<(), CliError> {
    let a_files = json_files(a_dir)?;
    let b_files = json_files(b_dir)?;
    let a_label = a_dir.display().to_string();
    let b_label = b_dir.display().to_string();
    let a_name = a_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dir_a")
        .to_string();
    let b_name = b_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dir_b")
        .to_string();

    let mut names: Vec<String> = a_files.keys().chain(b_files.keys()).cloned().collect();
    names.sort();
    names.dedup();

    let mut differences: Vec<Difference> = Vec::new();
    for name in &names {
        match (a_files.get(name), b_files.get(name)) {
            (Some(a_path), Some(b_path)) => {
                let a_value = read_json(name, a_path)?;
                let b_value = read_json(name, b_path)?;
                if let Some(diff) = diff_case_file(name, &a_value, &b_value, &a_name, &b_name) {
                    differences.push(diff);
                }
            }
            (Some(a_path), None) => {
                read_json(name, a_path)?;
                differences.push(Difference {
                    file: name.clone(),
                    lines: vec![format!("  - file only in {a_label}")],
                });
            }
            (None, Some(b_path)) => {
                read_json(name, b_path)?;
                differences.push(Difference {
                    file: name.clone(),
                    lines: vec![format!("  + file only in {b_label}")],
                });
            }
            (None, None) => {}
        }
    }

    println!("diff-vectors: {a_label} -> {b_label}");
    if differences.is_empty() {
        println!("identical ({} JSON files)", names.len());
        return Ok(());
    }
    for diff in &differences {
        println!("file {}", diff.file);
        for line in &diff.lines {
            println!("{line}");
        }
    }
    println!(
        "{} file(s) differ, {} file(s) compared",
        differences.len(),
        names.len()
    );
    Err(CliError::verify(format!(
        "diff-vectors: {} of {} file(s) differ",
        differences.len(),
        names.len()
    )))
}

/// Run `diff-vectors <dir_a> <dir_b>`.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let mut positional: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "unknown argument `{other}` for diff-vectors\n{USAGE}"
                )))
            }
            other => positional.push(other),
        }
        index += 1;
    }
    if positional.len() != 2 {
        return Err(CliError::usage(format!(
            "expected <dir_a> and <dir_b>, got {} argument(s)\n{USAGE}",
            positional.len()
        )));
    }
    let (a, b) = (Path::new(positional[0]), Path::new(positional[1]));
    for dir in [a, b] {
        if !dir.is_dir() {
            return Err(CliError::io(format!(
                "vector directory does not exist: {}",
                dir.display()
            )));
        }
    }
    run_diff(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vec_doc(cases: Value) -> Value {
        json!({ "version": 1, "formula": "f", "cases": cases })
    }

    #[test]
    fn key_order_and_whitespace_are_not_drift() {
        let a = vec_doc(json!([{ "name": "x", "input": { "b": 1, "a": 2 }, "output": "aa" }]));
        let b = vec_doc(json!([{ "output": "aa", "input": { "a": 2, "b": 1 }, "name": "x" }]));
        assert!(diff_case_file("v.json", &a, &b, "a", "b").is_none());
    }

    #[test]
    fn changed_output_is_reported_field_level() {
        let a = vec_doc(json!([{ "name": "x", "output": "aa" }]));
        let b = vec_doc(json!([{ "name": "x", "output": "bb" }]));
        let diff = diff_case_file("v.json", &a, &b, "a", "b").unwrap();
        let text = diff.lines.join("\n");
        assert!(text.contains("~ case `x`"), "{text}");
        assert!(text.contains("- aa"), "{text}");
        assert!(text.contains("+ bb"), "{text}");
    }

    #[test]
    fn added_and_removed_cases_are_named() {
        let a = vec_doc(json!([{ "name": "x" }, { "name": "gone" }]));
        let b = vec_doc(json!([{ "name": "x" }, { "name": "new" }]));
        let diff = diff_case_file("v.json", &a, &b, "a", "b").unwrap();
        let text = diff.lines.join("\n");
        assert!(text.contains("- case `gone` only in a"), "{text}");
        assert!(text.contains("+ case `new` only in b"), "{text}");
    }
}
