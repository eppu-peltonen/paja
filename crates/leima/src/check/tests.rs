use super::{describe, outcomes, Checked, Failed, Outcome, Report, Structure};

fn commands() -> Vec<String> {
    ["fmt", "clippy", "test"].map(String::from).to_vec()
}

#[test]
fn the_checks_before_a_failure_passed_and_those_after_it_did_not_run() {
    let failed = Failed {
        at: 1,
        command: "clippy".into(),
        printed: String::new(),
    };
    let fared: Vec<Outcome> = outcomes(&commands(), Some(&failed), &["fmt".into()])
        .into_iter()
        .map(|checked| checked.outcome)
        .collect();
    assert_eq!(fared, [Outcome::TimedOut, Outcome::Failed, Outcome::NotRun]);
    assert!(outcomes(&commands(), None, &[])
        .iter()
        .all(|checked| checked.outcome == Outcome::Passed));
}

#[test]
fn the_report_names_each_check_and_ends_with_the_verdict_and_the_failures_tail() {
    let report = Report {
        commit: "0123456789".into(),
        standard: "abcdef0123".into(),
        on: "origin/main".into(),
        quick: false,
        structure: Structure {
            rules: 2,
            failed: 0,
            inherited: 1,
        },
        checks: vec![
            Checked {
                command: "fmt".into(),
                outcome: Outcome::Passed,
            },
            Checked {
                command: "test".into(),
                outcome: Outcome::Failed,
            },
        ],
        passed: false,
        failure: Some("`test` failed:\n\none\ntwo\nthree".into()),
        repeated: None,
    };
    let said = describe(&report);
    assert!(said.starts_with("Vasara on commit 0123456, by the standard on origin/main (abcdef0)"));
    assert!(said.contains("\n  passed    structure (2 rules, 0 made worse, 1 inherited)"));
    assert!(
        said.contains("\n  passed    fmt\n  failed    test\n"),
        "{said}"
    );
    assert!(said.ends_with("\nfailed"), "{said}");
    assert_eq!(report.failure_tail(2).unwrap(), "two\nthree");
}
