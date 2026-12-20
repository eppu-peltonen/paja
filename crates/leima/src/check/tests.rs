use std::collections::VecDeque;

use super::{
    at_failure, describe, outcomes, quick_stopped, run_quick, Checked, Ended, Failed, Outcome,
    Report, Shell, Structure,
};

fn commands() -> Vec<String> {
    ["fmt", "clippy", "test"].map(String::from).to_vec()
}

fn fared(checked: Vec<Checked>) -> Vec<Outcome> {
    checked.into_iter().map(|checked| checked.outcome).collect()
}

#[test]
fn the_checks_before_a_failure_passed_and_those_after_it_did_not_run() {
    let failed = Failed {
        at: 1,
        command: "clippy".into(),
        printed: String::new(),
    };
    let stopped = at_failure(Some(&failed));
    assert_eq!(
        fared(outcomes(&commands(), stopped, &["fmt".into()])),
        [Outcome::TimedOut, Outcome::Failed, Outcome::NotRun]
    );
    assert!(outcomes(&commands(), None, &[])
        .iter()
        .all(|checked| checked.outcome == Outcome::Passed));
}

/// A shell that starts nothing: each command ends as scripted, in turn.
struct Scripted(VecDeque<Ended>);

impl Shell for Scripted {
    fn run(&mut self, _command: &str) -> anyhow::Result<Ended> {
        Ok(self.0.pop_front().unwrap_or(Ended::NoTimeLeft))
    }
}

#[test]
fn quick_checks_never_started_for_want_of_time_are_not_run_not_passed() {
    let timed_out = Ended::TimedOut(std::process::Output {
        status: std::process::ExitStatus::default(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    });
    let mut shell = Scripted([timed_out, Ended::NoTimeLeft].into());
    let quick = run_quick(&mut shell, &commands()).unwrap();
    assert_eq!(
        fared(outcomes(
            &commands(),
            quick_stopped(&quick),
            &quick.timed_out
        )),
        [Outcome::TimedOut, Outcome::NotRun, Outcome::NotRun]
    );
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
