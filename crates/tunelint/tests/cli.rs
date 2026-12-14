use std::process::{Command, Output};

fn tunelint(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tunelint"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn reports_problems_and_fails() {
    let out = tunelint(&["check", "train.jsonl", "--eval", "eval.jsonl"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "train.jsonl:3: DUP001 error: duplicate of train.jsonl:1\n\
         train.jsonl:4: CHAT005 error: conversation has no assistant message\n\
         train.jsonl:5: FMT001 error: invalid JSON: key must be a string at line 1 column 2\n\
         eval.jsonl:1: LEAK001 error: also in the training split at train.jsonl:2\n"
    );
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "6 records checked: 4 errors, 0 warnings\n"
    );
}

#[test]
fn clean_file_passes() {
    let out = tunelint(&["check", "clean.jsonl"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}

#[test]
fn json_output_is_one_object_per_line() {
    let out = tunelint(&[
        "check",
        "train.jsonl",
        "--format",
        "json",
        "--ignore",
        "DUP001,FMT001",
    ]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["code"], "CHAT005");
    assert_eq!(lines[0]["line"], 4);
    assert_eq!(lines[0]["severity"], "error");
}

#[test]
fn usage_errors_exit_with_2() {
    assert_eq!(tunelint(&["check", "missing.jsonl"]).status.code(), Some(2));
    let out = tunelint(&["check", "clean.jsonl", "--ignore", "NOPE1"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn config_file_is_applied_and_flags_add_to_it() {
    // Turns DUP001 off and makes CHAT005 a warning; FMT001 stays an error.
    let out = tunelint(&["check", "train.jsonl", "--config", "settings.toml"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "train.jsonl:4: CHAT005 warning: conversation has no assistant message\n\
         train.jsonl:5: FMT001 error: invalid JSON: key must be a string at line 1 column 2\n"
    );

    let out = tunelint(&[
        "check",
        "train.jsonl",
        "--config",
        "settings.toml",
        "--ignore",
        "FMT001",
    ]);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn bad_config_is_a_usage_error() {
    for file in ["bad-key.toml", "bad-rule.toml", "missing.toml"] {
        let out = tunelint(&["check", "clean.jsonl", "--config", file]);
        assert_eq!(out.status.code(), Some(2), "{file}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn github_output_is_workflow_commands() {
    let out = tunelint(&["check", "train.jsonl", "--format", "github"]);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        stdout.lines().next().unwrap(),
        "::error file=train.jsonl,line=3,title=DUP001::duplicate of train.jsonl:1"
    );
    assert_eq!(stdout.lines().count(), 3);
}
