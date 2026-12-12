//! The wait for a pull request's CI: how long checks may take to appear and to finish, when a
//! pull request without checks is the builder's (the default branch moved on in a way the change
//! conflicts with), and the questions for the person when the wait ends without an answer.

use anyhow::Result;

use super::{Landing, Pushed};
use crate::forge::{Checks, Forge};
use crate::mestari::{lines, CI_FILE};

/// Whether the repository has CI Paja waits for before landing (`.paja/ci` on the default
/// branch).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CiMode {
    /// Wait for the pull request's CI checks to pass (the default).
    Required,
    /// No CI: land on Vasara's checks and the reviewers alone.
    None,
}

/// How long a run waits for a pull request's CI, in minutes, when `.paja/ci` names no `wait`.
pub(crate) const CI_WAIT_MINUTES: u64 = 120;
/// The longest `wait` `.paja/ci` may name, in minutes: a day.
const CI_WAIT_MAX: u64 = 1440;

/// `.paja/ci`'s text: `required` (also when the file is missing or empty) or `none`, and with
/// `required` an optional `wait <minutes>` line, how long a pull request's CI may take before
/// the run stops waiting and asks the person. Returns the mode and the wait in minutes; an
/// error says what is wrong with the file, for the caller to name the branch it was read from.
pub(crate) fn parse_ci(text: &str) -> std::result::Result<(CiMode, u64), String> {
    let mut mode = None;
    let mut wait = None;
    for line in lines(text) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [w @ ("required" | "none")] => {
                if mode.is_some() {
                    return Err(format!(
                        "has `{line}` after an earlier `required` or `none` line; keep one"
                    ));
                }
                mode = Some(if *w == "none" {
                    CiMode::None
                } else {
                    CiMode::Required
                });
            }
            ["wait", minutes] => {
                if wait.is_some() {
                    return Err(format!(
                        "has `{line}` after an earlier `wait` line; keep one"
                    ));
                }
                match minutes.parse::<u64>() {
                    Ok(m) if (1..=CI_WAIT_MAX).contains(&m) => wait = Some(m),
                    _ => {
                        return Err(format!(
                            "has `{line}`, but the wait is a whole number of minutes from 1 to \
                             {CI_WAIT_MAX}"
                        ))
                    }
                }
            }
            _ => {
                return Err(format!(
                    "must hold `required` or `none`, and with `required` an optional \
                     `wait <minutes>` line; `{line}` is not one of them"
                ))
            }
        }
    }
    let mode = mode.unwrap_or(CiMode::Required);
    if mode == CiMode::None && wait.is_some() {
        return Err("says `none` and names a `wait`, which only `required` has".to_string());
    }
    Ok((mode, wait.unwrap_or(CI_WAIT_MINUTES)))
}

/// Whether `err` is a step that `stop now` (or a second Ctrl-C) ended.
pub(crate) fn stopped(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::Interrupted)
    })
}

/// How the wait for a pull request's CI ended, short of a question for the person.
#[derive(Debug)]
pub(crate) enum Ci {
    /// Every check passed.
    Passed,
    /// A check failed: the failed checks and the end of the failed job's log.
    Failed { checks: String, log: Option<String> },
    /// No checks started, and the default branch moved on in a way the change conflicts with:
    /// what happened, for the builder.
    Conflicts(String),
}

/// CI still going at the limit `.paja/ci`'s `wait` sets, or no checks at all within [`APPEAR`]:
/// the question for the person, once the run has waited for CI again as often as Mestari's rules
/// allow. Never the builder's to fix, whatever else happened during the wait.
#[derive(Debug)]
pub(crate) struct CiTimedOut(String);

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
pub(crate) fn wait_for_ci(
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

/// Wait for CI on `pr`: None when it is green, else how the landing ends. A red CI is the
/// builder's to fix, like a failed check: the pull request stays open and the next round
/// pushes to it. So is a pull request GitHub runs no CI on because the default branch moved on
/// in a way the change conflicts with: the next round merges it in.
pub(super) fn await_ci(on: &Pushed, pr: &str, ci_wait: u64) -> Result<Option<Landing>> {
    let moved = || on.vcs.conflicts_past(on.target, on.judged);
    let why = match wait_for_ci(on.forge, pr, ci_wait, &moved) {
        Ok(Ci::Passed) => return Ok(None),
        Ok(Ci::Failed { checks, log }) => {
            let mut why = format!(
                "CI failed on {pr}, so Paja did not land it. CI runs on GitHub's machines, which \
                 differ from this one (no git identity, a fresh checkout, other temp folders), so \
                 fix the cause so the change passes there too:\n\n{checks}"
            );
            if let Some(log) = log {
                why.push_str(&format!("\n\nThe end of the failed job's log:\n\n{log}"));
            }
            why
        }
        Ok(Ci::Conflicts(text)) => {
            let why = format!(
                "CI did not run on {pr}, so Paja did not land it: {text}. Merge the default \
                 branch in and resolve the conflicts, so GitHub runs the checks."
            );
            return Ok(Some(Landing::Retry {
                why,
                conflict: true,
            }));
        }
        // `stop now` ended the wait: the run stops, and the next one resumes the item.
        Err(err) if stopped(&err) => return Err(err),
        // A `gh` or network error is not the builder's to fix either.
        Err(err) => {
            let why = match err.downcast_ref::<CiTimedOut>() {
                Some(late) => late.to_string(),
                None => format!("CI did not report on {pr}, so Paja did not land it:\n\n{err:#}"),
            };
            return Ok(Some(Landing::Late(why)));
        }
    };
    Ok(Some(Landing::Retry {
        why,
        conflict: false,
    }))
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
