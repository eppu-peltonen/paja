//! The wait for a pull request's CI: how long checks may take to appear and to finish, when a
//! pull request without checks is the builder's (the default branch moved on in a way the change
//! conflicts with), and the questions for the person when the wait ends without an answer.

use anyhow::Result;

use super::{Ask, Landing, Pushed};
use crate::forge::{CheckHistory, Checks, Forge};
use crate::mestari::CI_FILE;

pub(in crate::mestari) mod mode;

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
    /// None failed, but these were cancelled, still so after one more look: CI never finished.
    Cancelled { checks: String },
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

/// How often, while every listed check has passed but one that ran before is missing, Paja looks
/// again: each look is a watch and a query of the check history.
const LATE_AGAIN: std::time::Duration = std::time::Duration::from_secs(30);

/// How long after the checks were found cancelled Paja looks at them once more: a person may
/// start the cancelled job again, or a newer push start them all, and either shows by then.
const CANCELLED_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether a wait whose checks were found cancelled looks at them once more, after `waited` of
/// a wait of at most `limit`, when it `looked_again` already: only once, and only when the look
/// fits in the wait.
fn look_again(looked_again: bool, waited: std::time::Duration, limit: std::time::Duration) -> bool {
    !looked_again && waited + CANCELLED_AGAIN < limit
}

/// Wait until GitHub has registered checks on the pull request, then until they finish, for
/// at most `minutes` in all (`.paja/ci`'s `wait`; debug builds: `PAJA_TEST_CI_WAIT_MS`). A
/// pull request that gets no checks at all is not treated as green, and neither is CI still
/// going at the limit, which is a [`CiTimedOut`]: the run holds the repository's turn to land
/// while it waits, so a CI that hangs would otherwise hold up every landing there. Checks that
/// never appear within [`APPEAR`] are a [`CiTimedOut`] too, unless the default branch moved on
/// meanwhile (`moved`, asked every [`MOVED_AFTER`] and when the wait ends; a fetch, so at most
/// seven per wait). `stop now` ends the wait at once, though not in the middle of that fetch.
/// Every listed check passed is green only once each check that ran before ([`expected`]) has
/// finished on the head too, and a second watch, which lists them all, says they passed; till
/// then it is CI still going, looked at every [`LATE_AGAIN`].
///
/// A cancelled check is never green: CI didn't finish. Paja starts nothing again itself; it
/// looks once more after [`CANCELLED_AGAIN`], when that fits in the wait, since a person or a
/// newer push may have started the checks again, and a check still cancelled then ends the wait.
///
/// How the wait ended, as a [`Ci`], or the question for the person as an error.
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
    let mut looked_again = false;
    loop {
        let mut checks = forge.watch_checks(pr, deadline)?;
        if checks == Checks::Passed {
            // Every listed check passed, but one that ran before may not be listed yet: a job
            // queued for a busy runner, or a workflow GitHub hasn't started. It is still going,
            // never passed.
            match expected(&forge.check_history(pr)?) {
                Expected::Nothing => return Ok(Ci::Passed),
                // One may have appeared and ended after the watch, maybe red: a second watch
                // lists every one of them and says how each ended.
                Expected::Finished => checks = forge.watch_checks(pr, deadline)?,
                Expected::Missing(missing) => {
                    if start.elapsed() + LATE_AGAIN >= limit {
                        return Err(still_going(pr, limit, minutes, "", &missing).into());
                    }
                    pause(LATE_AGAIN)?;
                    continue;
                }
            }
        }
        match checks {
            Checks::Passed => return Ok(Ci::Passed),
            Checks::Failed { checks, log } => return Ok(Ci::Failed { checks, log }),
            Checks::Cancelled { checks } => {
                if !look_again(looked_again, start.elapsed(), limit) {
                    return Ok(Ci::Cancelled { checks });
                }
                looked_again = true;
                pause(CANCELLED_AGAIN)?;
                continue;
            }
            Checks::Running(table) => {
                return Err(still_going(pr, limit, minutes, &table, &[]).into())
            }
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
        pause(AGAIN)?;
    }
}

/// Sleep for `again` before the next try, in short steps, so `stop now` isn't left waiting
/// between two tries: an error when it ended the wait.
fn pause(again: std::time::Duration) -> Result<()> {
    let next = std::time::Instant::now() + again;
    while std::time::Instant::now() < next {
        if crate::platform::interrupts() >= 2 {
            return Err(crate::platform::stopped_error().into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

/// How the checks a pull request's history expects on its head stand, once a watch said every
/// listed check passed.
#[derive(Debug, PartialEq, Eq)]
enum Expected {
    /// The history expects none.
    Nothing,
    /// Each has finished on the head; how each ended is the next watch's to say.
    Finished,
    /// These, by name, haven't finished on the head.
    Missing(Vec<String>),
}

/// [`Expected`] for `history`: each check that ran on the pull request's earlier commits or on
/// the pull request last merged into the default branch. A watch of the checks only knows those
/// already created, so one of these that hasn't appeared would otherwise pass unseen.
fn expected(history: &CheckHistory) -> Expected {
    let mut expected = history.earlier.union(&history.last_merged).peekable();
    if expected.peek().is_none() {
        return Expected::Nothing;
    }
    let missing: Vec<String> = expected
        .filter(|name| !history.finished.contains(*name))
        .cloned()
        .collect();
    if missing.is_empty() {
        Expected::Finished
    } else {
        Expected::Missing(missing)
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
        // Not the builder's to fix, and no agent can start CI again: the person is asked.
        Ok(Ci::Cancelled { checks }) => return Ok(Some(Landing::Ask(cancelled(pr, &checks)))),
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

/// The question for CI on `pr` whose `checks` were cancelled when the wait ended.
fn cancelled(pr: &str, checks: &str) -> Ask {
    Ask {
        question: format!(
            "CI cancelled on {pr}, so Paja did not land it: a cancelled check never counts as \
             passed, and these were still cancelled when Paja last looked:\n\n{}\n\nThe change \
             itself needs nothing: push again to re-run CI, or re-run the cancelled checks on \
             GitHub, then answer, and Paja checks this pull request's CI again before it lands.",
            fenced(checks)
        ),
        happened: format!(
            "The reviewers approved the change and its checks passed, but CI on {pr} was \
             cancelled before it finished."
        ),
        option: Some(
            "Push again to re-run CI, then wait for it and land the change if it is green.".into(),
        ),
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
/// showed them and those that ran before but are `missing` here.
fn still_going(
    pr: &str,
    limit: std::time::Duration,
    minutes: u64,
    checks: &str,
    missing: &[String],
) -> CiTimedOut {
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
    if !missing.is_empty() {
        text.push_str(&format!(
            "\n\nEvery check GitHub listed passed, but these ran on this pull request's earlier \
             commits or on the pull request last merged into the default branch, and have not \
             finished on this one. A job may be queued for a busy runner, or its workflow not \
             started yet. If one no longer runs on this pull request (it was renamed or removed, \
             or its workflow runs only for some paths), merge the pull request yourself once \
             the other checks have passed.\n\n{}",
            fenced(&missing.join("\n"))
        ));
    }
    let checks = checks.trim();
    if !checks.is_empty() {
        text.push_str(&format!(
            "\n\nThe checks when Paja stopped waiting:\n\n{}",
            fenced(checks)
        ));
    }
    CiTimedOut(text)
}

/// `text` in a fence longer than any run of backticks in it, so none can end it.
fn fenced(text: &str) -> String {
    let mut fence = "```".to_string();
    while text.contains(fence.as_str()) {
        fence.push('`');
    }
    format!("{fence}\n{text}\n{fence}")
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
    fn cancelled_checks_are_looked_at_once_more_when_the_wait_has_room() {
        use super::look_again;
        let min = |m: u64| std::time::Duration::from_secs(m * 60);
        assert!(look_again(false, min(3), min(30)));
        // Only once.
        assert!(!look_again(true, min(3), min(30)));
        // Not past the wait's end.
        assert!(!look_again(false, min(29) + min(1) / 2, min(30)));
        assert!(!look_again(false, min(0), min(0)));
    }

    #[test]
    fn the_timeout_question_shows_the_checks_in_a_fence_it_cannot_end() {
        let question = super::still_going(
            "https://example.com/pull/1",
            std::time::Duration::from_secs(60),
            1,
            "odd ``` name\tpending\t0",
            &[],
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
            &[],
        );
        assert!(!quiet.to_string().contains("The checks when"), "{quiet}");
        assert!(quiet.to_string().contains("after 1 second,"), "{quiet}");
    }

    #[test]
    fn a_check_that_ran_before_and_has_not_finished_here_is_missing() {
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
        let history = crate::forge::CheckHistory {
            earlier: set(&["checks", "unity"]),
            last_merged: set(&["checks", "desk"]),
            finished: set(&["checks", "lint"]),
        };
        use super::{expected, Expected};
        let missing = vec!["desk".to_string(), "unity".to_string()];
        assert_eq!(expected(&history), Expected::Missing(missing.clone()));
        // A pull request with no history expects nothing beyond what the watch lists.
        assert_eq!(expected(&Default::default()), Expected::Nothing);
        let all = crate::forge::CheckHistory {
            finished: set(&["checks", "desk", "unity"]),
            ..history
        };
        assert_eq!(expected(&all), Expected::Finished);
        let named = super::still_going(
            "https://example.com/pull/1",
            std::time::Duration::from_secs(60),
            1,
            "",
            &missing,
        )
        .to_string();
        assert!(named.ends_with("\n```\ndesk\nunity\n```"), "{named}");
        assert!(named.contains("have not finished on this one"), "{named}");
    }
}
