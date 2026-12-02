//! Owns the end of a run: the turn to land, landing and waiting for CI, and escalating to the
//! person.
//!
//! Used by: `mod`, `arbiter`, `pool`.

use std::ops::ControlFlow;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::json;

use super::progress::progress;
use super::{git, record, stop_point, CiMode, Config, RunReport, Scene, CI_FILE};
use crate::ahjo::{self, Env};
use crate::comment::{redact_for_comment, QUOTED_CHARS};
use crate::forge::{
    no_merge_method, Checks, Forge, MergeMethod, NewPullRequest, RepoSettings, Unmergeable,
    Unmerged,
};
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};
use crate::run::{EV_CHECKED, EV_ESCALATED, EV_LANDED, EV_PUSHED, EV_ROUND, EV_STARTED, EV_STEP};

/// A run that waits for another to finish landing in the same repository:
/// `{repo, number, round}`. Single runs write it as pool workers do, so it is a `run.*` event.
pub(super) const EV_MERGING: &str = "run.merging";
/// A run that takes its turn to land: `{repo, number, round}`. It holds the turn until the
/// change lands, or goes back to its builder.
pub(super) const EV_LANDING: &str = "run.landing";
/// The name [`EV_MERGING`] had in logs written before the rename, read as it.
pub(super) const OLD_MERGING: &str = "pool.merging";
/// The name [`EV_LANDING`] had in logs written before the rename, read as it.
pub(super) const OLD_LANDING: &str = "pool.landing";

/// An event's kind with the turn-to-land events under their current names, so a log written
/// before the rename reads the same.
pub(super) fn turn_kind(event: &crate::events::Event) -> &str {
    match event.kind.as_str() {
        OLD_MERGING => EV_MERGING,
        OLD_LANDING => EV_LANDING,
        other => other,
    }
}

/// How often a run waiting for its turn to land looks again.
const LAND_TICK: std::time::Duration = std::time::Duration::from_millis(500);

/// Wait for this repository's turn to land, taken under the home lock and held for as long as
/// the returned lock lives. Recorded as `run.merging` while it waits, `run.landing` once taken.
/// Turns go in the order runs began to wait, a pool's workers and single runs alike (`paja pool
/// status` lists a pool's workers in that order): a free turn is taken only when no run of the
/// repository still waiting has waited longer. A run back from its builder after a conflict or
/// failed checks at the turn waits again from the back. A `stop now` ends the wait.
///
/// While it waits, the run holds its item's merging lock ([`Home::try_merging_lock`]), which
/// is what tells the others it still waits: a `run.merging` left by a run that stopped or
/// died, or by one whose item a new run has claimed but not brought to the turn yet, holds no
/// one up. The log is read only when the turn is free, which is seldom; while the longest
/// waiting run hasn't looked yet, each other waiter reads it once a tick.
pub(super) fn land_turn(home: &Home, item: &WorkItem, round: u32) -> Result<crate::home::RunLock> {
    let data = json!({ "repo": item.repo, "number": item.number, "round": round });
    // The seq of this run's `run.merging`, once it waits, and the lock that says it does.
    let mut waiting: Option<(u64, Option<crate::home::RunLock>)> = None;
    let mut announced = false;
    let mut probe_failed = false;
    loop {
        {
            let lock = home.lock()?;
            if let Some(turn) = home.try_land_lock(&item.repo)? {
                let events = home.events().read_all()?;
                let failed = std::cell::Cell::new(None);
                // A probe that fails counts as nobody waiting, so a lock file Paja can't read
                // costs the order, never the landing.
                let held = |n: u64| {
                    home.merging_held(&item.repo, n).unwrap_or_else(|err| {
                        failed.set(Some(format!("{err:#}")));
                        false
                    })
                };
                let mine = waiting.as_ref().map(|(seq, _)| *seq);
                let ahead = waiting_ahead(&events, &item.repo, item.number, mine, held);
                if let Some(err) = failed.take().filter(|_| !probe_failed) {
                    probe_failed = true;
                    progress(&format!(
                        "couldn't tell whether another run waits to land, so turns may not go \
                         in order: {err}"
                    ));
                }
                if ahead.is_empty() {
                    home.events().append(&lock, EV_LANDING, data)?;
                    return Ok(turn);
                }
                // Not this run's turn: the longest waiting takes it at its next look.
                drop(turn);
            }
            if waiting.is_none() {
                let merging = home.try_merging_lock(&item.repo, item.number)?;
                // The run lock makes the item this run's alone, so another holder means a run
                // that outlived its run lock; this run still waits, but others can't see it.
                if merging.is_none() {
                    progress(&format!(
                        "another process holds #{}'s merging lock, so runs waiting after this \
                         one may land first",
                        item.number
                    ));
                }
                let event = home.events().append(&lock, EV_MERGING, data.clone())?;
                waiting = Some((event.seq, merging));
            }
        }
        if !announced {
            announced = true;
            progress("another change is landing in this repository; waiting for its turn");
        }
        stop_point()?;
        std::thread::sleep(LAND_TICK);
    }
}

/// The items of `repo` other than `number` whose runs have waited for the turn to land longer
/// than this one: since `mine`, the seq of this run's `run.merging`, or at all when it hasn't
/// waited yet. An item's latest `run.started`, `run.merging`, `run.landing`, `run.round` or
/// `run.landed` says whether it waits, and only a run still waiting (`held`: its item's merging
/// lock is held) counts, so a run stopped or ended while it waited holds no one up.
fn waiting_ahead(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
    mine: Option<u64>,
    held: impl Fn(u64) -> bool,
) -> Vec<u64> {
    let mut latest: std::collections::BTreeMap<u64, &crate::events::Event> = Default::default();
    for e in events {
        if e.data["repo"] != repo
            || ![EV_STARTED, EV_MERGING, EV_LANDING, EV_ROUND, EV_LANDED].contains(&turn_kind(e))
        {
            continue;
        }
        if let Some(n) = e.data["number"].as_u64().filter(|n| *n != number) {
            latest.insert(n, e);
        }
    }
    latest
        .into_iter()
        .filter(|(_, e)| turn_kind(e) == EV_MERGING && mine.is_none_or(|mine| e.seq < mine))
        .map(|(n, _)| n)
        .filter(|n| held(*n))
        .collect()
}

/// The commit Paja last pushed as `item`'s branch, by its latest `run.pushed`.
fn last_pushed(home: &Home, item: &WorkItem) -> Result<Option<String>> {
    Ok(home
        .events()
        .read_all()?
        .iter()
        .rev()
        .filter(|e| e.kind == EV_PUSHED)
        .filter(|e| e.data["repo"] == item.repo.as_str() && e.data["number"] == item.number)
        .find_map(|e| e.data["commit"].as_str().map(str::to_string)))
}

/// The `--force-with-lease` for pushing `judged` to `refname`, decided from what origin has
/// right now (`remote`), never from the local remote-tracking ref, which can be stale (GitHub
/// deleted the branch when an earlier run of this item landed), missing (another checkout
/// pushed it) or moved by any `git fetch`:
///
/// - no such branch: expect none;
/// - a commit `judged` already holds (`holds`; an earlier round's push the change builds on),
///   or the commit Paja itself last pushed for this item (`pushed`, its latest `run.pushed`; a
///   round that rewrote it):
///   expect that commit, since overwriting it loses nothing of anyone else's;
/// - anything else, a commit this repository may not even have: `None`, and nothing is pushed.
///
/// The remote checks the expected value during the push, so a branch that moves after this look
/// is refused too.
fn choose_lease(
    refname: &str,
    remote: Option<&str>,
    holds: bool,
    pushed: Option<&str>,
) -> Option<String> {
    match remote {
        None => Some(format!("--force-with-lease={refname}:")),
        Some(sha) if holds || pushed == Some(sha) => {
            Some(format!("--force-with-lease={refname}:{sha}"))
        }
        Some(_) => None,
    }
}

/// [`choose_lease`] for `item`'s branch `refname`, asking origin from the worktree `dir`; an
/// error names `repo`, which outlives the worktree, and the fix.
fn lease(
    home: &Home,
    item: &WorkItem,
    repo: &Path,
    dir: &Path,
    refname: &str,
    judged: &str,
) -> Result<String> {
    let listed = git(dir, &["ls-remote", "--heads", "origin", refname]).with_context(|| {
        format!(
            "checking whether {refname} is on origin before pushing it; check the network and \
             that `git ls-remote origin` works in {}",
            repo.display()
        )
    })?;
    // `ls-remote` matches patterns by trailing path parts, so only the exact refname counts.
    let remote = listed.lines().find_map(|line| {
        let (sha, name) = line.split_once('\t')?;
        (name.trim() == refname).then(|| sha.trim().to_string())
    });
    let holds = remote
        .as_deref()
        .is_some_and(|sha| git(dir, &["merge-base", "--is-ancestor", sha, judged]).is_ok());
    let pushed = last_pushed(home, item)?;
    let branch = refname.trim_start_matches("refs/heads/");
    choose_lease(refname, remote.as_deref(), holds, pushed.as_deref()).with_context(|| {
        format!(
            "{refname} on origin is at {}, which neither this change builds on nor Paja pushed, \
             so Paja didn't push over it. Look at it with `git fetch origin {branch}` and `git \
             log {judged}..FETCH_HEAD` in {}, save anything there that is needed (`git \
             format-patch {judged}..FETCH_HEAD`), then delete the branch on origin (`git push \
             origin --delete {branch}`) and answer the item to land it",
            remote.as_deref().unwrap_or_default(),
            repo.display()
        )
    })
}

/// How a landing attempt ended.
pub(super) enum Landing {
    /// Landed.
    Done(RunReport),
    /// It can't land without a decision: the question, which Mestari's arbiter reads before it
    /// goes to the person.
    Escalate(String),
    /// A question no agent can settle (a repository setting, or a merge found after the worktree
    /// was freed, which leaves the arbiter nothing to read): it goes straight to the person with
    /// Mestari's own brief, `happened` and, when there is one obvious answer, that `option`.
    Ask {
        question: String,
        happened: String,
        option: Option<String>,
    },
    /// CI failed on the pull request: what the builder needs to fix it in another round.
    Retry(String),
}

/// Push `judged` as the environment's branch and land it through `forge`. `judged` is the commit
/// Vasara's checks and the reviewers saw, or that commit with the latest default branch merged
/// in, which the checks saw again; not whatever the branch points at now, since code run in the
/// worktree could have moved it. The caller holds the repository's turn to land.
pub(super) fn land(
    scene: &Scene,
    forge: &dyn Forge,
    rounds: u32,
    judged: &str,
    config: &Config,
    unsettled: &[String],
) -> Result<Landing> {
    let (home, repo, env, item) = (scene.home, scene.repo, scene.env, scene.item);
    let method = match merge_method(&config.target, &item.repo) {
        Ok(method) => method,
        Err(ask) => return Ok(ask),
    };
    push(home, item, repo, env, judged)?;
    let publish = |pr: &str| super::publish::on_pr(home, repo, item, pr);
    let on = Pushed {
        home,
        repo,
        item,
        forge,
        branch: &env.branch,
        target: &config.target.branch,
        judged,
        rounds,
        publish: &publish,
    };
    let description = Description::new(item, unsettled, config.ci);
    let pr = match open_and_check(&on, &description, config.ci, config.ci_wait)? {
        ControlFlow::Continue(pr) => pr,
        ControlFlow::Break(landing) => return Ok(landing),
    };
    // Free the worktree first: gh deletes the local branch too, which git refuses while a
    // worktree has it checked out.
    ahjo::remove(home, &env.name, true)?;
    merge(&on, &pr, method, config.ci)
}

/// The merge method `target` allows, or the question for a repository `repo` that allows none.
fn merge_method(target: &RepoSettings, repo: &str) -> Result<MergeMethod, Landing> {
    target.merge_method().ok_or_else(|| Landing::Ask {
        question: no_merge_method(repo),
        happened: "Paja built, checked and reviewed the change, but the repository allows no \
                   merge method it can use, which only a person can change."
            .to_string(),
        option: None,
    })
}

/// How landing names a merge method to the person: "merges into main, by squash".
pub(super) fn by(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Squash => "by squash",
        MergeMethod::Rebase => "by rebase",
        MergeMethod::Merge => "by a merge commit",
    }
}

/// Push `judged` as the environment's branch under a lease on what origin has, and record it.
fn push(home: &Home, item: &WorkItem, repo: &Path, env: &Env, judged: &str) -> Result<()> {
    let refname = format!("refs/heads/{}", env.branch);
    let lease = lease(home, item, repo, &env.path, &refname, judged)?;
    git(
        &env.path,
        &[
            "push",
            "-q",
            // No `-u`: that would write the branch into the shared git configuration, which
            // other runs' guards watch.
            "origin",
            &format!("{judged}:{refname}"),
            &lease,
        ],
    )
    .with_context(|| {
        format!(
            "pushing {refname} to origin failed; check the network and that {} can push to \
             origin (`git push --dry-run origin {judged}:{refname}`). If git says `stale info`, \
             the branch moved on origin while Paja pushed: answer the item to run it again",
            repo.display()
        )
    })?;
    // Recorded at once, before anything after the push can fail, so a later landing knows the
    // branch holds Paja's own commit.
    record(
        home,
        EV_PUSHED,
        json!({ "repo": item.repo, "number": item.number, "commit": judged }),
    )?;
    Ok(())
}

/// A landing's pull request description: what it closes and how it was judged, then, after
/// the link to the run record once there is one, the findings it lands without and, with no
/// CI, that it landed without.
struct Description {
    head: String,
    body: String,
}

impl Description {
    fn new(item: &WorkItem, unsettled: &[String], ci: CiMode) -> Self {
        let head = format!(
            "Closes #{}.\n\nBuilt and landed by Paja: Vasara's checks passed and an independent \
             reviewer agent approved it.",
            item.number
        );
        let mut body = String::new();
        if !unsettled.is_empty() {
            body.push_str(
                "\n\nReviewers left these findings: ones outside this change, or still open at \
                 the round limit. No issue was filed for them.\n",
            );
            for finding in unsettled {
                body.push_str(&format!("\n- {}", finding.replace('\n', "\n  ")));
            }
        }
        if ci == CiMode::None {
            body.push_str(&format!(
                "\n\nThis repository has no CI (`{CI_FILE}` is `none`), so Paja landed it on \
                 Vasara's checks and the reviewers alone."
            ));
        }
        Description { head, body }
    }

    /// The description with the link to the run record's comment, when there is one.
    fn with(&self, link: Option<&str>) -> String {
        let link = link
            .map(|url| format!("\n\nHow Paja built it, round by round: [the run record]({url})."))
            .unwrap_or_default();
        format!("{}{link}{}", self.head, self.body)
    }
}

/// What a landing works with once its commit is pushed.
struct Pushed<'a> {
    home: &'a Home,
    repo: &'a Path,
    item: &'a WorkItem,
    forge: &'a dyn Forge,
    /// The branch the pull request merges.
    branch: &'a str,
    /// The default branch it merges into.
    target: &'a str,
    judged: &'a str,
    rounds: u32,
    /// Publishes the run record on a pull request: the comment's URL, when it was published
    /// ([`super::publish::on_pr`] in a run).
    publish: &'a dyn Fn(&str) -> Option<String>,
}

/// Open the pull request, or reuse the branch's open one, and wait for its CI unless the
/// repository has none (`ci`). Continues with the pull request to merge, or breaks with how the
/// landing ends: back to the builder for a red CI, or a question.
fn open_and_check(
    on: &Pushed,
    description: &Description,
    ci: CiMode,
    ci_wait: u64,
) -> Result<ControlFlow<Landing, String>> {
    let pr = open_pr(on, description, ci)?;
    // CI must be green before landing; a red CI is a failed check, not a merge.
    if ci == CiMode::None {
        progress(&format!("opened {pr}; the repository has no CI, landing"));
        return Ok(ControlFlow::Continue(pr));
    }
    progress(&format!("opened {pr}; waiting for CI"));
    Ok(match await_ci(on, &pr, ci_wait)? {
        Some(landing) => ControlFlow::Break(landing),
        None => ControlFlow::Continue(pr),
    })
}

/// The pull request of the change, with this round's description and the run record published
/// on it: the branch's open one, reused, or a new one.
fn open_pr(on: &Pushed, description: &Description, ci: CiMode) -> Result<String> {
    let (home, repo, item) = (on.home, on.repo, on.item);
    // Reuse this branch's pull request only while it is still open, with this round's body.
    let reused = on.forge.open_pull_request(on.branch).ok().flatten();
    let pr = match &reused {
        Some(url) => url.clone(),
        None => on.forge.create_pull_request(&NewPullRequest {
            base: on.target,
            head: on.branch,
            title: &format!("{} (#{})", item.title, item.number),
            body: &description.with(None),
        })?,
    };
    // Someone following the run sees the pull request from here on.
    record(
        home,
        EV_STEP,
        json!({
            "repo": item.repo, "number": item.number, "round": on.rounds,
            "role": if ci == CiMode::None { "land" } else { "ci" }, "pr": pr,
        }),
    )?;
    // The run record goes on the pull request, and its body links to it. Neither stops the
    // landing when it fails.
    let link = (on.publish)(&pr);
    // A reused pull request keeps the link an earlier round added when this round's
    // publishing failed: the comment is probably still there.
    let link_in_body = link.clone().or_else(|| {
        reused
            .as_ref()
            .and_then(|_| super::publish::kept_link(home, item))
    });
    if reused.is_some() {
        // The description is only for people: a failed edit leaves last round's and the
        // landing carries on.
        let text = description.with(link_in_body.as_deref());
        if let Err(err) = on.forge.describe_pull_request(&pr, &text) {
            progress(&format!(
                "couldn't update {pr}'s description, so it lists last round's findings: {err:#}"
            ));
            if link.is_some() {
                super::publish::link_failed(home, repo, item, &err);
            }
        }
    } else if link.is_some() {
        // A new pull request's body is edited once, now that the comment it links to exists.
        let text = description.with(link.as_deref());
        if let Err(err) = on.forge.describe_pull_request(&pr, &text) {
            super::publish::link_failed(home, repo, item, &err);
        }
    }
    Ok(pr)
}

/// Wait for CI on `pr`: None when it is green, else how the landing ends. A red CI is the
/// builder's to fix, like a failed check: the pull request stays open and the next round
/// pushes to it.
fn await_ci(on: &Pushed, pr: &str, ci_wait: u64) -> Result<Option<Landing>> {
    let (checks, log) = match wait_for_ci(on.forge, pr, ci_wait) {
        Ok(None) => return Ok(None),
        Ok(Some(red)) => red,
        // `stop now` ended the wait: the run stops, and the next one resumes the item.
        Err(err) if stopped(&err) => return Err(err),
        Err(err) => {
            if let Some(late) = err.downcast_ref::<CiTimedOut>() {
                return Ok(Some(Landing::Escalate(late.to_string())));
            }
            // Only a failed check, or checks that never start because the default branch
            // moved on (GitHub runs none on a conflicting pull request), is the builder's to
            // fix. A `gh` or network error, or a repository whose workflows never run, is not.
            let text = format!("{err:#}");
            let never_started = text.contains("no CI checks appeared");
            if !(never_started && default_branch_moved(on.repo, on.target, on.judged)) {
                let question =
                    format!("CI did not report on {pr}, so Paja did not land it:\n\n{text}");
                return Ok(Some(Landing::Escalate(question)));
            }
            (text, None)
        }
    };
    let mut why = format!(
        "CI failed on {pr}, so Paja did not land it. CI runs on GitHub's machines, which differ \
         from this one (no git identity, a fresh checkout, other temp folders), so fix the cause \
         so the change passes there too:\n\n{checks}"
    );
    if let Some(log) = log {
        why.push_str(&format!("\n\nThe end of the failed job's log:\n\n{log}"));
    }
    Ok(Some(Landing::Retry(why)))
}

/// Merge `pr` with `method`, and record the landing. A merge the forge refuses, or that no
/// longer applies, is a question for the person; any other failure is an error.
fn merge(on: &Pushed, pr: &str, method: MergeMethod, ci: CiMode) -> Result<Landing> {
    let (home, item) = (on.home, on.item);
    if let Err(Unmerged { why, error, advice }) = on.forge.merge(&item.repo, pr, method) {
        return match why {
            Unmergeable::Refused(why) => Ok(Landing::Ask {
                question: format!(
                    "GitHub refused to merge {pr} {}:\n\n{error:#}\n\n{why}",
                    by(method)
                ),
                happened: format!(
                    "Paja built, checked and reviewed the change and CI passed on {pr}, but \
                     GitHub refused the merge."
                ),
                option: None,
            }),
            // The default branch moved again after the catch-up. The branch is kept; the
            // person can queue the item again and Paja merges the new tip in.
            Unmergeable::Conflict => Ok(Landing::Ask {
                question: format!(
                    "{pr} no longer merges: the default branch moved while the review and CI \
                     ran, so Paja did not land it:\n\n{error:#}\n\nAnswer that it should try \
                     again and Paja will merge the new tip into the branch and check it again."
                ),
                happened: format!(
                    "Paja built, checked and reviewed the change and CI passed on {pr}, but the \
                     default branch moved on before the merge."
                ),
                option: Some(
                    "Try again: merge the new tip into the branch and check it again.".to_string(),
                ),
            }),
            // Only a hint on top of the error, for a repository with no CI.
            Unmergeable::ChecksRequired if ci == CiMode::None => Err(error).with_context(|| {
                format!(
                    "merging {pr}: {CI_FILE} is `none`, but the default branch's protection \
                         still requires status checks; remove that requirement, or put \
                         `required` in {CI_FILE} and add a workflow"
                )
            }),
            Unmergeable::ChecksRequired | Unmergeable::Failed => match advice {
                Some(advice) => Err(error).context(advice),
                None => Err(error),
            },
        };
    }
    // Merged: from here nothing may turn this into an escalation.
    let _ = jono::set_status(home, &item.repo, item.number, Status::Landed, Some(pr));
    // What the landing shows on a dashboard: best effort, since the merge is done either way.
    let merge_commit = on.forge.merge_commit(pr);
    let checks_passed = home.events().read_all().ok().and_then(|events| {
        events
            .iter()
            .rev()
            .find(|e| {
                e.kind == EV_CHECKED
                    && e.data["repo"] == item.repo
                    && e.data["number"] == item.number
            })
            .and_then(|e| e.data["checks_passed"].as_u64())
    });
    let _ = record(
        home,
        EV_LANDED,
        json!({
            "repo": item.repo, "number": item.number, "pr": pr, "rounds": on.rounds,
            "merge_commit": merge_commit, "checks_passed": checks_passed,
        }),
    );
    progress(&format!("landed #{} ({pr})", item.number));
    // The record's last edit shows the landing.
    let _ = (on.publish)(pr);
    Ok(Landing::Done(RunReport::Landed {
        number: item.number,
        pr: pr.to_string(),
        rounds: on.rounds,
    }))
}

/// Whether `branch` on origin has moved past what `judged` holds. A fetch that fails counts
/// as not moved, so the caller escalates rather than spending a round.
fn default_branch_moved(repo: &Path, branch: &str, judged: &str) -> bool {
    let Ok(tip) = super::fetch_tip(repo, branch) else {
        return false;
    };
    git(repo, &["merge-base", "--is-ancestor", &tip, judged]).is_err()
}

pub(super) fn escalated(
    home: &Home,
    repo: &Path,
    env: &Env,
    item: &WorkItem,
    question: &str,
    brief: Option<&jono::Brief>,
    rounds: u32,
) -> Result<RunReport> {
    // The branch keeps the work; the worktree and its ports are freed.
    let _ = ahjo::remove(home, &env.name, true);
    let failed = escalate(home, repo, item, question, brief, rounds)?;
    progress(&parked_line(
        &format!("#{} needs a decision", item.number),
        item.number,
        failed,
    ));
    Ok(RunReport::Escalated {
        number: item.number,
        question: question.to_string(),
        rounds,
    })
}

/// The progress line for a parked item: where the question is and how to retry come first,
/// so a long gh error at the end can't push them out of the line.
pub(super) fn parked_line(what: &str, number: u64, comment_error: Option<anyhow::Error>) -> String {
    let retry = format!("answer with `paja work answer {number} \"<your answer>\"`");
    match comment_error {
        None => format!("{what}; asked on the issue ({retry})"),
        Some(err) => format!(
            "{what}; couldn't comment on the issue, so see `paja work show {number}` for the \
             question ({retry}); gh said: {err:#}"
        ),
    }
}

/// Ask the person on the issue, and park the item until they answer. Returns the comment's
/// error when it didn't reach the issue.
pub(super) fn escalate(
    home: &Home,
    repo: &Path,
    item: &WorkItem,
    question: &str,
    brief: Option<&jono::Brief>,
    rounds: u32,
) -> Result<Option<anyhow::Error>> {
    // Park the item first, so it never stays active if the comment fails.
    jono::set_status_with(
        home,
        &item.repo,
        item.number,
        Status::Escalated,
        Some(question),
        brief,
    )?;
    record(
        home,
        EV_ESCALATED,
        json!({ "repo": item.repo, "number": item.number, "rounds": rounds }),
    )?;
    // The item is parked either way; a failed comment must not escalate it a second time.
    // The caller reports it, cleaned for the terminal.
    let asked = comment(home, repo, item, question).err();
    // The run record goes with it: on the pull request once there is one, else on the issue.
    super::publish::parked(home, repo, item);
    tell(home, repo, item);
    Ok(asked)
}

/// Tell the person the item needs them (Posti), next to the comment on the issue, which
/// GitHub doesn't notify them about when it is posted with their own token.
pub(super) fn tell(home: &Home, repo: &Path, item: &WorkItem) {
    let notice = crate::posti::Notice::escalated(&item.repo, item.number, &item.title);
    tell_with(home, repo, item, &notice);
}

/// [`tell`], with `notice` as what Posti sends.
pub(super) fn tell_with(home: &Home, repo: &Path, item: &WorkItem, notice: &crate::posti::Notice) {
    // The notice first: labelling makes up to three `gh` calls, which a slow GitHub could hold
    // up.
    crate::posti::send(home, repo, notice);
    if let Err(err) = jono::mark_needs_answer(home, repo, item.number) {
        progress(&format!(
            "couldn't label #{} as waiting for an answer: {err:#}",
            item.number
        ));
    }
}

/// Ask the person on the issue. The question can quote CI logs or review text, so it is
/// redacted first: the issue is public.
pub(super) fn comment(home: &Home, repo: &Path, item: &WorkItem, question: &str) -> Result<()> {
    let question = redact_for_comment(question, repo, home.root(), QUOTED_CHARS);
    let body = format!(
        "**Paja needs a decision on this issue.**\n\n{question}\n\nAnswer with \
         `paja work answer {n} \"<your answer>\"` (or `/paja:answer` in Claude Code). That records \
         the answer for Paja's next run and queues the item again; a reply here alone doesn't \
         reach the next run.",
        n = item.number
    );
    super::comment_on(home, repo, item.number, &body)
}

/// Whether `err` is a step that `stop now` (or a second Ctrl-C) ended.
fn stopped(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::Interrupted)
    })
}

/// CI still going at the limit `.paja/ci`'s `wait` sets: the question for the person. Never
/// the builder's to fix, so the run escalates it whatever else happened during the wait.
#[derive(Debug)]
struct CiTimedOut(String);

impl std::fmt::Display for CiTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CiTimedOut {}

/// Wait until GitHub has registered checks on the pull request, then until they finish, for
/// at most `minutes` in all (`.paja/ci`'s `wait`; debug builds: `PAJA_TEST_CI_WAIT_MS`). A
/// pull request that gets no checks at all is not treated as green, and neither is CI still
/// going at the limit, which is a [`CiTimedOut`]: the run holds the repository's turn to land
/// while it waits, so a CI that hangs would otherwise hold up every landing there. `stop now`
/// ends the wait at once.
///
/// None when the checks passed; when one failed, the failed checks and the end of the failed
/// job's log, the builder's to fix. Checks that end otherwise (cancelled) are an error and
/// escalate.
fn wait_for_ci(
    forge: &dyn Forge,
    pr: &str,
    minutes: u64,
) -> Result<Option<(String, Option<String>)>> {
    const APPEAR: std::time::Duration = std::time::Duration::from_secs(300);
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
    loop {
        match forge.watch_checks(pr, deadline)? {
            Checks::Passed => return Ok(None),
            Checks::Failed { checks, log } => return Ok(Some((checks, log))),
            Checks::Running(table) => return Err(still_going(pr, limit, minutes, &table).into()),
            Checks::NoneYet => {}
        }
        // No checks yet: that is the workflows' to fix, not a hung CI, so it keeps its own
        // message, cut to the limit when that is shorter.
        let waited = start.elapsed();
        if waited > APPEAR || waited + AGAIN >= limit {
            bail!(
                "no CI checks appeared on {pr} within {}; check the workflows",
                long(APPEAR.min(limit))
            );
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
        1 => "1 second".to_string(),
        s if s < 60 => format!("{s} seconds"),
        60..=119 => "1 minute".to_string(),
        s => format!("{} minutes", s / 60),
    }
}

#[cfg(test)]
mod on_the_fake;

#[cfg(test)]
mod tests {
    #[test]
    fn a_push_expects_what_origin_has_only_when_nothing_of_anyone_else_s_is_lost() {
        let r = "refs/heads/paja/w";
        let choose = super::choose_lease;
        assert_eq!(
            choose(r, None, false, None).unwrap(),
            format!("--force-with-lease={r}:")
        );
        let expect = format!("--force-with-lease={r}:abc");
        assert_eq!(choose(r, Some("abc"), true, None).unwrap(), expect);
        assert_eq!(choose(r, Some("abc"), false, Some("abc")).unwrap(), expect);
        assert!(choose(r, Some("abc"), false, Some("def")).is_none());
        assert!(choose(r, Some("abc"), false, None).is_none());
    }

    #[test]
    fn the_turn_to_land_goes_to_the_run_that_waited_longest() {
        use super::*;
        let ev = |seq: u64, kind: &str, number: u64| crate::events::Event {
            seq,
            kind: kind.to_string(),
            data: json!({ "repo": "o/r", "number": number }),
            v: 1,
            ts_ms: 0,
        };
        let events = vec![
            ev(1, EV_STARTED, 5),
            ev(2, EV_STARTED, 6),
            ev(3, EV_STARTED, 7),
            ev(4, EV_MERGING, 6),
            ev(5, EV_MERGING, 7),
            ev(6, EV_MERGING, 5),
            // Another repository's waiter never counts.
            crate::events::Event {
                seq: 7,
                kind: EV_MERGING.to_string(),
                data: json!({ "repo": "o/other", "number": 8 }),
                v: 1,
                ts_ms: 0,
            },
        ];
        let all = |_: u64| true;
        // #6 waited first, so it goes first; #7 and #5 wait behind it, in that order.
        assert!(waiting_ahead(&events, "o/r", 6, Some(4), all).is_empty());
        assert_eq!(waiting_ahead(&events, "o/r", 7, Some(5), all), [6]);
        assert_eq!(waiting_ahead(&events, "o/r", 5, Some(6), all), [6, 7]);
        // A run that hasn't waited yet queues behind every waiter.
        assert_eq!(waiting_ahead(&events, "o/r", 9, None, all), [5, 6, 7]);
        // A waiter whose run is gone holds no one up.
        assert!(waiting_ahead(&events, "o/r", 7, Some(5), |n| n != 6).is_empty());
        // Nor does one whose item moved on: a round, a landing or a new run since it waited.
        for kind in [EV_LANDING, EV_ROUND, EV_LANDED, EV_STARTED] {
            let mut moved = events.clone();
            moved.push(ev(8, kind, 6));
            assert!(
                waiting_ahead(&moved, "o/r", 7, Some(5), all).is_empty(),
                "{kind}"
            );
        }
        // A log written before the rename says `pool.merging` and `pool.landing`: read the same.
        let renamed = |events: &[crate::events::Event]| -> Vec<crate::events::Event> {
            events
                .iter()
                .cloned()
                .map(|mut e| {
                    e.kind = match e.kind.as_str() {
                        EV_MERGING => OLD_MERGING.to_string(),
                        EV_LANDING => OLD_LANDING.to_string(),
                        _ => e.kind,
                    };
                    e
                })
                .collect()
        };
        let old = renamed(&events);
        assert_eq!(waiting_ahead(&old, "o/r", 5, Some(6), all), [6, 7]);
        let mut took_turn = events.clone();
        took_turn.push(ev(8, EV_LANDING, 6));
        assert_eq!(
            waiting_ahead(&renamed(&took_turn), "o/r", 5, Some(6), all),
            [7]
        );
        // A log upgraded midway: #6 began to wait before the rename, #7 and #5 after.
        let mut mixed = events.clone();
        mixed[3].kind = OLD_MERGING.to_string();
        assert_eq!(waiting_ahead(&mixed, "o/r", 5, Some(6), all), [6, 7]);
        assert_eq!(waiting_ahead(&mixed, "o/r", 7, Some(5), all), [6]);
        // #6 then takes the turn under the new name, and waits no more.
        mixed.push(ev(8, EV_LANDING, 6));
        assert_eq!(waiting_ahead(&mixed, "o/r", 5, Some(6), all), [7]);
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
