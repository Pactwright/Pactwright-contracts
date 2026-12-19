//! #163: `pact-sign stroops` converts decimal amounts and i128 stroops with integer math only.

mod support;

use support::{assert_exit, run};

fn convert(flag: &str, value: &str) -> std::process::Output {
    run(&["stroops", flag, value])
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn stroops_to_and_from_decimal_are_exact() {
    for (decimal, stroops) in [
        ("0.0000001", "1"),
        ("1", "10000000"),
        ("0.75", "7500000"),
        ("1000000.1234567", "10000001234567"),
        (
            "17014118346046923173168730371588.4105727",
            "170141183460469231731687303715884105727",
        ),
    ] {
        let out = convert("--to-stroops", decimal);
        assert_exit(&out, 0, decimal);
        assert_eq!(stdout(&out), stroops, "{decimal}");
    }
    for (stroops, decimal) in [
        ("1", "0.0000001"),
        ("0", "0.0000000"),
        ("10000000", "1.0000000"),
        ("7500000", "0.7500000"),
    ] {
        let out = convert("--from-stroops", stroops);
        assert_exit(&out, 0, stroops);
        assert_eq!(stdout(&out), decimal, "{stroops}");
    }
    let out = run(&["stroops", "--to-stroops=2.5"]);
    assert_eq!(stdout(&out), "25000000");
}

#[test]
fn stroops_rejects_eight_decimals_notation_signs_and_overflow() {
    let rejected_decimals = [
        "0.00000001",
        "1e7",
        "1E-7",
        "-1",
        "-0.0000001",
        "+1",
        "1.",
        ".5",
        "1,5",
        "abc",
        "",
        "17014118346046923173168730371588.4105728",
        "99999999999999999999999999999999999999999",
    ];
    for bad in rejected_decimals {
        let out = convert("--to-stroops", bad);
        assert_exit(&out, 1, bad);
        assert!(out.stdout.is_empty(), "{bad} printed {}", stdout(&out));
    }
    for bad in [
        "-1",
        "1.5",
        "1e3",
        "+7",
        "170141183460469231731687303715884105728",
        "",
    ] {
        let out = convert("--from-stroops", bad);
        assert_exit(&out, 1, bad);
        assert!(out.stdout.is_empty(), "{bad}");
    }
    let message =
        String::from_utf8_lossy(&convert("--to-stroops", "0.00000001").stderr).into_owned();
    assert!(message.contains("8 fractional digits"), "{message}");
}

#[test]
fn stroops_requires_exactly_one_direction() {
    for args in [
        vec!["stroops"],
        vec!["stroops", "--to-stroops"],
        vec!["stroops", "--to-stroops", "1", "--from-stroops", "1"],
        vec!["stroops", "--round", "1"],
        vec!["stroops", "1"],
    ] {
        assert_exit(&run(&args), 1, &format!("{args:?}"));
    }
}
