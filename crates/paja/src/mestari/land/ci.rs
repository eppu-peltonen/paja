//! The wait for a pull request's CI: how long checks may take to appear and to finish, when a
//! pull request without checks is the builder's (the default branch moved on in a way the change
//! conflicts with), and the questions for the person when the wait ends without an answer.

use std::path::Path;

use anyhow::Result;

use crate::forge::{Checks, Forge};
use crate::mestari::{git, CI_FILE};

/// How the wait for a pull request's CI ended, short of a question for the person.
#[derive(Debug)]
pub(super) enum Ci {
    /// Every check passed.
    Passed,
    /// A check failed: the failed checks and the end of the failed job's log.
    Failed { checks: String, log: Option<String> },
    /// No checks started, and the default branch moved on in a way the change conflicts with:
    /// what happened, for the builder.
    Conflicts(String),
}

/// Whether `branch` on origin has moved past what `judged` holds in a way the pull request
/// can't merge: GitHub runs no CI on a pull request that conflicts with its base. A tip that
/// merges cleanly with `judged` (`git merge-tree`) is no reason for missing checks, so it counts
/// as not moved; a git too old for `merge-tree --write-tree` counts any move. A fetch that fails
/// counts as not moved, so the wait for checks goes on and, if none come, escalates rather than
/// spending a round.
pub(super) fn default_branch_moved(repo: &Path, branch: &str, judged: &str) -> bool {
    let Ok(tip) = crate::mestari::fetch_tip(repo, branch) else {
        return false;
    };
    if git(repo, &["merge-base", "--is-ancestor", &tip, judged]).is_ok() {
        return false;
    }
    let merged = crate::mestari::git_command()
        .arg("-C")
        .arg(repo)
        .args(["merge-tree", "--write-tree", &tip, judged])
        .output();
    // 0: merges cleanly; 1: conflicts; anything else: no answer, so the move counts.
    !matches!(merged.map(|out| out.status.code()), Ok(Some(0)))
}

/// CI still going at the limit `.paja/ci`'s `wait` sets, or no checks at all within [`APPEAR`]:
/// the question for the person. Never the builder's to fix, so the run escalates it whatever
/// else happened during the wait.
#[derive(Debug)]
pub(super) struct CiTimedOut(String);

impl std::fmt::Display for CiTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CiTimedOut {}

/// How long a pull request may have no checks at all before Paja stops waiting for them. GitHub
/// can take many minutes to start a workflow when it is busy, so checks missing after a few
/// minutes are usually only late; a workflow that never runs on pull requests is the rarer
/// case, and the wait for it ends here rather than at `.paja/ci`'s `wait`.
const APPEAR: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// How often, while a pull request has no checks, Paja looks whether the default branch moved on
/// meanwhile: GitHub runs none on a pull request that conflicts with it, so waiting longer for
/// them would only hold up the builder, who merges it in.
const MOVED_AFTER: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Wait until GitHub has registered checks on the pull request, then until they finish, for
/// at most `minutes` in all (`.paja/ci`'s `wait`; debug builds: `PAJA_TEST_CI_WAIT_MS`). A
/// pull request that gets no checks at all is not treated as green, and neither is CI still
/// going at the limit, which is a [`CiTimedOut`]: the run holds the repository's turn to land
/// while it waits, so a CI that hangs would otherwise hold up every landing there. Checks that
/// never appear within [`APPEAR`] are a [`CiTimedOut`] too, unless the default branch moved on
/// meanwhile (`moved`, asked every [`MOVED_AFTER`] and when the wait ends; a fetch, so at most
/// seven per wait). `stop now` ends the wait at once, though not in the middle of that fetch.
///
/// How the wait ended, as a [`Ci`], or the question for the person as an error. Checks that end
/// otherwise (cancelled) are an error and escalate.
pub(super) fn wait_for_ci(
    forge: &dyn Forge,
    pr: &str,
    minutes: u64,
    moved: &dyn Fn() -> bool,
) -> Result<Ci> {
    const AGAIN: std::time::Duration = std::time::Duration::from_secs(10);
    let limit = std::env::var("PAJA_TEST_CI_WAIT_MS")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .and_then(|ms| ms.parse().ok())
        .map_or(
            std::time::Duration::from_secs(minutes * 60),
            std::time::Duration::from_millis,
        );
    let start = std::time::Instant::now();
    let deadline = start + limit;
    let mut looked = std::time::Duration::ZERO;
    loop {
        match forge.watch_checks(pr, deadline)? {
            Checks::Passed => return Ok(Ci::Passed),
            Checks::Failed { checks, log } => return Ok(Ci::Failed { checks, log }),
            Checks::Running(table) => return Err(still_going(pr, limit, minutes, &table).into()),
            Checks::NoneYet => {}
        }
        // No checks yet: GitHub may only be slow to start them, so the wait goes on, but not
        // for a pull request it won't run them on.
        let waited = start.elapsed();
        if let NoneYet::Look { give_up } = none_yet(waited, limit, AGAIN, looked) {
            looked = waited;
            if moved() {
                let text = format!(
                    "no CI checks appeared within {}, because the default branch moved on \
                     meanwhile in a way this change conflicts with, and GitHub runs none on a \
                     pull request that conflicts with its base",
                    long(waited.min(limit))
                );
                return Ok(Ci::Conflicts(text));
            }
            if give_up {
                return Err(no_checks(pr, &long(APPEAR.min(limit))).into());
            }
        }
        // In short steps, so `stop now` isn't left waiting between two tries.
        let next = std::time::Instant::now() + AGAIN;
        while std::time::Instant::now() < next {
            if crate::platform::interrupts() >= 2 {
                return Err(crate::platform::stopped_error().into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// What a wait whose pull request has no checks yet does next.
#[derive(Debug, PartialEq, Eq)]
enum NoneYet {
    /// Try again in a moment.
    Wait,
    /// Look whether the default branch moved on, and when it didn't, wait on unless `give_up`.
    Look { give_up: bool },
}

/// [`NoneYet`] after `waited` of a wait of at most `limit`, whose next try would be `again`
/// from now, when the default branch was last `looked` at that far into the wait (zero: not
/// yet): a look every [`MOVED_AFTER`], and the last one when the checks are given up on, past
/// [`APPEAR`] or at the limit.
fn none_yet(
    waited: std::time::Duration,
    limit: std::time::Duration,
    again: std::time::Duration,
    looked: std::time::Duration,
) -> NoneYet {
    let give_up = waited > APPEAR || waited + again >= limit;
    if give_up || waited.saturating_sub(looked) > MOVED_AFTER {
        NoneYet::Look { give_up }
    } else {
        NoneYet::Wait
    }
}

/// The question for a pull request that got no checks within `within`. GitHub is sometimes
/// that slow, so it says the change needs nothing and how to land it once the checks have run.
fn no_checks(pr: &str, within: &str) -> CiTimedOut {
    CiTimedOut(format!(
        "no CI checks appeared on {pr} within {within}, so Paja did not land it. GitHub is \
         sometimes slow to start them, so look at the pull request's checks on GitHub first: \
         they may have started since.\n\nThe change itself needs nothing: once its checks have \
         run, answer, and Paja checks this pull request's CI again before it lands. If they \
         never start, check the workflows: none runs on this pull request, so make one run on \
         `pull_request`."
    ))
}

/// The question for CI on `pr` still going after `limit`, with the checks as the forge last
/// showed them.
fn still_going(pr: &str, limit: std::time::Duration, minutes: u64, checks: &str) -> CiTimedOut {
    let mut text = format!(
        "CI on {pr} was still going after {}, so Paja stopped waiting for it and did not land \
         it. Look at the pull request's checks on GitHub: a job may be stuck, or queued with no \
         runner to take it. If this repository's CI takes longer, put `wait <minutes>` in \
         {CI_FILE} on the default branch (it is now {}).\n\nThe change itself needs nothing: \
         once the checks are unstuck or the wait is raised, answer, and Paja checks this pull \
         request's CI again before it lands.",
        long(limit),
        long(std::time::Duration::from_secs(minutes * 60))
    );
    let checks = checks.trim();
    if !checks.is_empty() {
        // A fence longer than any run of backticks in the table, so none can end it.
        let mut fence = "```".to_string();
        while checks.contains(fence.as_str()) {
            fence.push('`');
        }
        text.push_str(&format!(
            "\n\nThe checks when Paja stopped waiting:\n\n{fence}\n{checks}\n{fence}"
        ));
    }
    CiTimedOut(text)
}

/// `limit` as a person reads it: whole minutes, or seconds below one.
fn long(limit: std::time::Duration) -> String {
    match limit.as_secs() {
        // Rounded up: a wait cut short below a second is still a wait.
        0 | 1 => "1 second".to_string(),
        s if s < 60 => format!("{s} seconds"),
        60..=119 => "1 minute".to_string(),
        s => format!("{} minutes", s / 60),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pull_request_without_checks_waits_for_late_ones_and_looks_for_a_moved_branch() {
        use super::{none_yet, NoneYet};
        let min = |m: u64| std::time::Duration::from_secs(m * 60);
        let again = std::time::Duration::from_secs(10);
        let wait = NoneYet::Wait;
        let look = NoneYet::Look { give_up: false };
        let last = NoneYet::Look { give_up: true };
        // GitHub that is slow to start the workflow: well past five minutes, the wait goes on.
        assert_eq!(none_yet(min(1), min(120), again, min(0)), wait);
        assert_eq!(none_yet(min(14), min(120), again, min(11)), wait);
        // Every five minutes the default branch is looked at again.
        assert_eq!(none_yet(min(6), min(120), again, min(0)), look);
        assert_eq!(none_yet(min(7), min(120), again, min(6)), wait);
        assert_eq!(none_yet(min(12), min(120), again, min(6)), look);
        // Past half an hour, or at the limit when that comes first, the wait ends.
        assert_eq!(none_yet(min(31), min(120), again, min(28)), last);
        assert_eq!(none_yet(min(0), min(0) + again, again, min(0)), last);
        assert_eq!(none_yet(min(10), min(10), again, min(6)), last);
    }

    /// Only a move of the default branch that the change can't merge with counts: GitHub runs
    /// CI on a pull request whose base merely moved on, so missing checks there are only late.
    #[test]
    fn only_a_default_branch_the_change_conflicts_with_counts_as_moved() {
        use std::process::Command;
        let tmp = tempfile::tempdir().unwrap();
        let run = |dir: &std::path::Path, args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        // A git older than 2.38 has no `merge-tree --write-tree`, and counts any move.
        let usage = Command::new("git")
            .args(["merge-tree", "-h"])
            .output()
            .unwrap();
        if !String::from_utf8_lossy(&usage.stdout).contains("--write-tree") {
            return;
        }
        let origin = tmp.path().join("origin.git");
        let (repo, other) = (tmp.path().join("repo"), tmp.path().join("other"));
        run(
            tmp.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        let commit = |dir: &std::path::Path, file: &str, text: &str| {
            std::fs::write(dir.join(file), text).unwrap();
            run(dir, &["add", file]);
            run(dir, &["commit", "-qm", file]);
            run(dir, &["rev-parse", "HEAD"])
        };
        run(
            tmp.path(),
            &["clone", "-q", origin.to_str().unwrap(), "repo"],
        );
        commit(&repo, "a.txt", "base\n");
        run(&repo, &["push", "-q", "origin", "HEAD:main"]);
        run(
            tmp.path(),
            &["clone", "-q", origin.to_str().unwrap(), "other"],
        );
        let judged = commit(&repo, "a.txt", "change\n");
        assert!(!super::default_branch_moved(&repo, "main", &judged));
        commit(&other, "b.txt", "elsewhere\n");
        run(&other, &["push", "-q", "origin", "HEAD:main"]);
        assert!(!super::default_branch_moved(&repo, "main", &judged));
        commit(&other, "a.txt", "conflicting\n");
        run(&other, &["push", "-q", "origin", "HEAD:main"]);
        assert!(super::default_branch_moved(&repo, "main", &judged));
    }

    #[test]
    fn the_timeout_question_shows_the_checks_in_a_fence_it_cannot_end() {
        let question = super::still_going(
            "https://example.com/pull/1",
            std::time::Duration::from_secs(60),
            1,
            "odd ``` name\tpending\t0",
        )
        .to_string();
        assert!(question.contains("after 1 minute,") && question.contains("(it is now 1 minute)"));
        assert!(
            question.ends_with("\n````\nodd ``` name\tpending\t0\n````"),
            "{question}"
        );
        let quiet = super::still_going(
            "https://example.com/pull/1",
            std::time::Duration::from_secs(1),
            1,
            "",
        );
        assert!(!quiet.to_string().contains("The checks when"), "{quiet}");
        assert!(quiet.to_string().contains("after 1 second,"), "{quiet}");
    }
}
