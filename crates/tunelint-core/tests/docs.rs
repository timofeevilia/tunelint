//! Keeps `docs/rules.md` honest: every rule has a section, and every example
//! in it produces the rule it illustrates.

use tunelint_core::{Linter, Split, RULES};

/// Rules whose trigger cannot be written down as a short example.
const WITHOUT_EXAMPLE: &[&str] = &["FMT005", "LEN001"];

#[test]
fn every_rule_is_documented_with_a_working_example() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/rules.md");
    let text = std::fs::read_to_string(path).unwrap();
    let sections: Vec<&str> = text.split("\n## ").skip(1).collect();

    let documented: Vec<&str> = sections
        .iter()
        .map(|section| section.split_whitespace().next().unwrap())
        .collect();
    let known: Vec<&str> = RULES.iter().map(|rule| rule.code).collect();
    assert_eq!(documented, known, "sections must match the rule catalog");

    for (section, rule) in sections.iter().zip(RULES) {
        let heading = format!("{} {}", rule.code, rule.name);
        assert!(section.starts_with(&heading), "heading of {}", rule.code);
        let severity = format!("Severity: {}.", rule.severity.as_str());
        assert!(section.contains(&severity), "severity of {}", rule.code);

        // Text between fences: odd-numbered pieces of a split on the fence.
        let blocks: Vec<&str> = section
            .split("```")
            .skip(1)
            .step_by(2)
            .map(|block| block.strip_prefix("jsonl\n").expect("jsonl block"))
            .collect();
        if WITHOUT_EXAMPLE.contains(&rule.code) {
            assert!(blocks.is_empty());
            continue;
        }
        assert!(!blocks.is_empty(), "{} has no example", rule.code);

        // One block is a training file; a second one is the evaluation file.
        let mut linter = Linter::new();
        let mut found = Vec::new();
        for (block, split) in blocks.iter().zip([Split::Train, Split::Eval]) {
            linter
                .check_reader("example", split, block.as_bytes(), &mut |d| {
                    found.push(d.code)
                })
                .unwrap();
        }
        linter.finish(&mut |d| found.push(d.code));
        assert!(
            found.contains(&rule.code),
            "example for {} produced {found:?}",
            rule.code
        );
    }
}
