//! #166: `tools/pact-sign/README.md` documents exactly the commands `pact-sign --help` lists, and
//! every flag its examples use exists. Run with `cargo test -p pact-sign readme_sync`.

use std::{collections::BTreeSet, process::Command};

const README: &str = include_str!("../README.md");
const GLOBAL_FLAGS: &[&str] = &["--json", "--help", "-h", "--version", "-V"];

fn pact_sign(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "pact-sign {args:?} failed");
    String::from_utf8(out.stdout).unwrap()
}

/// The command names in the `commands:` block of `pact-sign --help`.
fn help_commands(help: &str) -> BTreeSet<String> {
    help.lines()
        .skip_while(|line| *line != "commands:")
        .skip(1)
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The `### \`name\`` headings of a README.
fn readme_commands(readme: &str) -> BTreeSet<String> {
    readme
        .lines()
        .filter_map(|line| line.strip_prefix("### `")?.strip_suffix('`'))
        .map(str::to_string)
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Prose,
    /// A `console` block: only `$ ` lines are commands, the rest is their output.
    Console,
    /// A `bash` block: every line is a command.
    Bash,
    /// Any other code block (`text` usage lines, `json` payloads).
    Other,
}

/// Every `pact-sign <command> ...` invocation in a `console` or `bash` code block, as the command
/// name and the `--flags` it passes. Shell comments are ignored.
fn readme_invocations(readme: &str) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    let mut block = Block::Prose;
    for line in readme.lines() {
        if let Some(fence) = line.strip_prefix("```") {
            block = match (block, fence) {
                (Block::Prose, "console") => Block::Console,
                (Block::Prose, "bash") => Block::Bash,
                (Block::Prose, _) => Block::Other,
                _ => Block::Prose,
            };
            continue;
        }
        let command_line = match block {
            Block::Console => match line.strip_prefix("$ ") {
                Some(command) => command,
                None => continue,
            },
            Block::Bash => line,
            Block::Prose | Block::Other => continue,
        };
        let mut rest = command_line.split(" #").next().unwrap_or("");
        while let Some(at) = rest.find("pact-sign ") {
            rest = &rest[at + "pact-sign ".len()..];
            let end = rest.find(['|', ';', ')']).unwrap_or(rest.len());
            let mut tokens = rest[..end].split_whitespace();
            let mut flags = Vec::new();
            let command = loop {
                match tokens.next() {
                    Some(flag) if flag.starts_with('-') => flags.push(flag.to_string()),
                    Some(command) => break command.to_string(),
                    None => break String::new(),
                }
            };
            flags.extend(
                tokens
                    .filter(|t| t.starts_with("--") && t.len() > 2)
                    .map(|t| t.split('=').next().unwrap().to_string()),
            );
            found.push((command, flags));
        }
    }
    found
}

/// Every mismatch between the help output, the README and each command's own `--help`.
fn problems(help: &str, readme: &str, usage_of: impl Fn(&str) -> String) -> Vec<String> {
    let listed = help_commands(help);
    let documented = readme_commands(readme);
    let mut problems = Vec::new();
    for missing in listed.difference(&documented) {
        problems.push(format!(
            "`{missing}` is in --help but has no README heading"
        ));
    }
    for stale in documented.difference(&listed) {
        problems.push(format!(
            "README documents `{stale}`, which --help does not list"
        ));
    }
    for (command, flags) in readme_invocations(readme) {
        if command.is_empty() || command.starts_with('$') {
            continue;
        }
        if !listed.contains(&command) {
            if command != "no-such" {
                problems.push(format!("README example runs unknown command `{command}`"));
            }
            continue;
        }
        let usage = usage_of(&command);
        for flag in flags {
            let known = GLOBAL_FLAGS.contains(&flag.as_str())
                || usage
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .any(|word| word == flag);
            if !known {
                problems.push(format!(
                    "README example passes `{flag}` to `{command}`, which its --help does not list"
                ));
            }
        }
    }
    problems
}

#[test]
fn readme_sync_documents_every_command_and_only_real_flags() {
    let help = pact_sign(&["--help"]);
    let listed = help_commands(&help);
    assert!(
        listed.len() >= 13,
        "parsed too few commands from --help: {listed:?}"
    );
    assert!(
        readme_invocations(README).len() >= 13,
        "parsed too few README examples"
    );
    let problems = problems(&help, README, |command| pact_sign(&[command, "--help"]));
    assert!(
        problems.is_empty(),
        "README is out of sync:\n{}",
        problems.join("\n")
    );
}

#[test]
fn readme_sync_every_command_has_a_runnable_help() {
    for command in help_commands(&pact_sign(&["--help"])) {
        let usage = pact_sign(&[&command, "--help"]);
        assert!(
            usage.starts_with(&format!("usage: pact-sign {command}")),
            "{command}: {usage}"
        );
    }
}

#[test]
fn readme_sync_catches_a_missing_stale_or_wrong_entry() {
    let help = "commands:\n  alpha            A\n  beta             B\n\nglobal flags:\n";
    let usage = |command: &str| format!("usage: pact-sign {command} [--real <x>]");
    let good = "### `alpha`\n```console\n$ pact-sign alpha --real 1\n```\n### `beta`\n";
    assert_eq!(problems(help, good, usage), Vec::<String>::new());

    let missing = "### `alpha`\n";
    assert_eq!(
        problems(help, missing, usage),
        ["`beta` is in --help but has no README heading"]
    );
    let stale = format!("{good}### `gamma`\n");
    assert_eq!(
        problems(help, &stale, usage),
        ["README documents `gamma`, which --help does not list"]
    );
    let bad_flag = good.replace("--real", "--fake");
    assert_eq!(
        problems(help, &bad_flag, usage),
        ["README example passes `--fake` to `alpha`, which its --help does not list"]
    );
    let unknown = format!("{good}```bash\npact-sign delta\n```\n");
    assert_eq!(
        problems(help, &unknown, usage),
        ["README example runs unknown command `delta`"]
    );
}
