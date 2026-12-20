use std::collections::VecDeque;
use std::process::{ExitStatus, Output};

use super::{judge, run_each, run_quick, Ended, Failed, Ran, Shell};

fn exited(code: i32) -> ExitStatus {
    #[cfg(unix)]
    let status = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
    #[cfg(windows)]
    let status = std::os::windows::process::ExitStatusExt::from_raw(u32::try_from(code).unwrap());
    status
}

fn output(code: i32, stdout: &str) -> Output {
    Output {
        status: exited(code),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

/// A shell that starts nothing: each command it is asked to run ends as scripted, in turn, and
/// passes once the script runs out.
#[derive(Default)]
struct Scripted {
    ends: VecDeque<Ended>,
    ran: Vec<String>,
}

impl Scripted {
    fn new(ends: Vec<Ended>) -> Scripted {
        Scripted {
            ends: ends.into(),
            ran: Vec::new(),
        }
    }
}

impl Shell for Scripted {
    fn run(&mut self, command: &str) -> anyhow::Result<Ended> {
        self.ran.push(command.to_string());
        Ok(self
            .ends
            .pop_front()
            .unwrap_or_else(|| Ended::Exited(output(0, ""))))
    }
}

fn checks() -> Vec<String> {
    ["fmt", "clippy", "test"].map(String::from).to_vec()
}

/// [`judge`] of [`checks`] with `shell`, each run's changes to the checkout as `moved` gives.
fn judged(shell: &mut Scripted, mut moved: Vec<Option<Vec<String>>>) -> super::Verdict {
    judge(&checks(), |part| {
        let failed = run_each(shell, part)?;
        let moved = if moved.is_empty() {
            None
        } else {
            moved.remove(0)
        };
        Ok(Ran { failed, moved })
    })
    .unwrap()
}

#[test]
fn checks_that_all_pass_pass() {
    let mut shell = Scripted::default();
    let verdict = judged(&mut shell, vec![]);
    assert_eq!(verdict.failure(false), None);
    assert_eq!(verdict.repeated, None);
    assert_eq!(shell.ran, checks());
}

#[test]
fn a_check_that_fails_twice_fails_and_stops_the_rest() {
    let mut shell = Scripted::new(vec![
        Ended::Exited(output(0, "")),
        Ended::Exited(output(1, "a lint")),
        Ended::Exited(output(1, "the lint again")),
    ]);
    let verdict = judged(&mut shell, vec![]);
    assert_eq!(
        verdict.failed,
        Some(Failed {
            at: 1,
            command: "clippy".into(),
            printed: "the lint again".into(),
        })
    );
    assert_eq!(
        verdict.failure(false).unwrap(),
        "`clippy` failed:\n\nthe lint again"
    );
    assert_eq!(verdict.repeated, None);
    // `test` never runs, and `clippy` runs once more and no more.
    assert_eq!(shell.ran, ["fmt", "clippy", "clippy"]);
}

#[test]
fn a_check_that_fails_then_passes_passes_and_is_named_repeated() {
    let mut shell = Scripted::new(vec![
        Ended::Exited(output(0, "")),
        Ended::Exited(output(101, "flaky")),
    ]);
    let verdict = judged(&mut shell, vec![]);
    assert_eq!(verdict.failure(false), None);
    assert_eq!(verdict.repeated.unwrap().printed, "flaky");
    assert_eq!(shell.ran, ["fmt", "clippy", "clippy", "test"]);
}

#[test]
fn a_check_that_changes_the_tree_fails_and_is_not_repeated() {
    let mut shell = Scripted::new(vec![Ended::Exited(output(1, "and it failed"))]);
    let changed = vec!["M src/gen.rs".to_string()];
    let verdict = judged(&mut shell, vec![Some(changed)]);
    // A failure that changed the tree is never run again: the tree isn't the commit's.
    assert_eq!(shell.ran, ["fmt"]);
    assert!(verdict.repeated.is_none());
    let mut shell = Scripted::default();
    let verdict = judged(&mut shell, vec![Some(vec!["?? out.txt".into()])]);
    let said = verdict.failure(false).unwrap();
    assert!(
        said.contains("changed the worktree or its commits."),
        "{said}"
    );
    assert!(said.contains("    ?? out.txt\n"), "{said}");
    let said = verdict.failure(true).unwrap();
    assert!(said.contains("the change was put back"), "{said}");
}

#[test]
fn a_check_out_of_time_fails_the_checks_and_passes_the_quick_ones() {
    let timed_out = || Ended::TimedOut(output(-1, "still building"));
    let mut shell = Scripted::new(vec![timed_out()]);
    let failed = run_each(&mut shell, &checks()).unwrap().unwrap();
    assert_eq!((failed.at, failed.command.as_str()), (0, "fmt"));
    assert!(failed.printed.contains("ran out of time"), "{failed:?}");
    assert!(failed.printed.ends_with("still building"), "{failed:?}");
    let mut shell = Scripted::new(vec![Ended::NoTimeLeft]);
    let failed = run_each(&mut shell, &checks()).unwrap().unwrap();
    assert!(failed.printed.contains("never started"), "{failed:?}");
    // The quick checks: one out of time is noted and the next runs; with no time left, none.
    let mut shell = Scripted::new(vec![timed_out(), Ended::Exited(output(0, ""))]);
    let quick = run_quick(&mut shell, &checks()).unwrap();
    assert_eq!((quick.failed, quick.timed_out), (None, vec!["fmt".into()]));
    assert_eq!(shell.ran, checks());
    let mut shell = Scripted::new(vec![timed_out(), Ended::NoTimeLeft]);
    let quick = run_quick(&mut shell, &checks()).unwrap();
    assert_eq!(shell.ran, ["fmt", "clippy"]);
    assert_eq!(quick.timed_out, ["fmt"]);
    let mut shell = Scripted::new(vec![Ended::Exited(output(2, "bad"))]);
    let quick = run_quick(&mut shell, &checks()).unwrap();
    assert_eq!(quick.failed.unwrap().feedback(), "`fmt` failed:\n\nbad");
    assert_eq!(shell.ran, ["fmt"]);
}

#[test]
fn the_clip_keeps_the_end_and_never_splits_a_character() {
    assert_eq!(super::clip_to("short", 10), "short");
    let clipped = super::clip_to(&"ä".repeat(100), 11);
    assert!(clipped.starts_with('…') && clipped.len() <= 11, "{clipped}");
    assert!(!clipped.contains('\u{FFFD}'));
}

#[test]
fn a_check_that_changes_the_tree_names_what_it_changed() {
    assert!(!super::moved(&[], true).contains("git status"));
    let said = super::moved(&["M frontend/src/routeTree.gen.ts".into()], true);
    assert!(
        said.contains("    M frontend/src/routeTree.gen.ts\n"),
        "{said}"
    );
    let many: Vec<String> = (0..25).map(|n| format!("?? f{n}")).collect();
    let said = super::moved(&many, true);
    assert!(
        said.contains("?? f19") && !said.contains("?? f20"),
        "{said}"
    );
    assert!(said.contains("... and 5 more"), "{said}");
}
