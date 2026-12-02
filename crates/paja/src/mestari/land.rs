//! Owns the end of a run: the turn to land, landing and waiting for CI, and escalating to the
//! person.
//!
//! Used by: `mod`, `arbiter`, `pool`.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::progress::progress;
use super::{
    clip, follow_ups, git, record, run_gh, stop_point, tail, CiMode, RepoSettings, RunReport,
    Scene, CI_FILE, MERGE, REBASE, SQUASH,
};
use crate::ahjo::{self, Env};
use crate::comment::{redact_for_comment, QUOTED_CHARS};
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

/// GitHub's limit for a pull request's description, in characters.
const PR_BODY_CHARS: usize = 65_536;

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

/// Push `judged` as the environment's branch and land it. `judged` is the commit Vasara's checks
/// and the reviewers saw, or that commit with the latest default branch merged in, which the
/// checks saw again; not whatever the branch points at now, since code run in the worktree could
/// have moved it. The caller holds the repository's turn to land.
#[expect(clippy::too_many_lines, reason = "split: push, PR, CI, merge")]
pub(super) fn land(
    scene: &Scene,
    rounds: u32,
    judged: &str,
    ci: CiMode,
    ci_wait: u64,
    target: &RepoSettings,
    unsettled: &[String],
) -> Result<Landing> {
    let (home, repo, env, item) = (scene.home, scene.repo, scene.env, scene.item);
    let gh = crate::gh::program();
    let branch = env.branch.as_str();
    let Some(merge_flag) = target.merge_flag() else {
        return Ok(Landing::Ask {
            question: no_merge_method(&item.repo),
            happened: "Paja built, checked and reviewed the change, but the repository allows no \
                       merge method it can use, which only a person can change."
                .to_string(),
            option: None,
        });
    };
    let refname = format!("refs/heads/{branch}");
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
    let title = format!("{} (#{})", item.title, item.number);
    let head = format!(
        "Closes #{}.\n\nBuilt and landed by Paja: Vasara's checks passed and an independent \
         reviewer agent approved it.",
        item.number
    );
    let mut body = String::new();
    if !unsettled.is_empty() {
        body.push_str(
            "\n\nReviewers left these findings: ones outside this change, or still open at the \
             round limit. No issue was filed for them.\n",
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
    // The body with the link to the run record's comment, when there is one. It goes in a
    // file: with ten findings of up to 4000 characters it is past Windows' command-line limit.
    let body_with = |link: Option<&str>| {
        let link = link
            .map(|url| format!("\n\nHow Paja built it, round by round: [the run record]({url})."))
            .unwrap_or_default();
        cut_short(format!("{head}{link}{body}"), PR_BODY_CHARS)
    };
    let edit_body = |url: &str, text: &str| -> Result<()> {
        let path = super::body_file(home, &format!("pr-{}", item.number), text)?;
        let edited = run_gh(
            repo,
            &["pr", "edit", url, "--body-file", &path.to_string_lossy()],
        );
        let _ = std::fs::remove_file(&path);
        edited.map(|_| ())
    };
    // Reuse this branch's pull request only while it is still open, with this round's body.
    let reused = run_gh(
        repo,
        &[
            "pr",
            "view",
            branch,
            "--json",
            "url,state",
            "--jq",
            "select(.state == \"OPEN\") | .url",
        ],
    )
    .ok()
    .filter(|url| !url.is_empty());
    let pr = match &reused {
        Some(url) => url.clone(),
        None => {
            let path = super::body_file(home, &format!("pr-{}", item.number), &body_with(None))?;
            let created = run_gh(
                repo,
                &[
                    "pr",
                    "create",
                    "--base",
                    &target.branch,
                    "--head",
                    branch,
                    "--title",
                    &title,
                    "--body-file",
                    &path.to_string_lossy(),
                ],
            );
            let _ = std::fs::remove_file(&path);
            created?
        }
    };
    // Someone following the run sees the pull request from here on.
    record(
        home,
        EV_STEP,
        json!({
            "repo": item.repo, "number": item.number, "round": rounds,
            "role": if ci == CiMode::None { "land" } else { "ci" }, "pr": pr,
        }),
    )?;
    // The run record goes on the pull request, and its body links to it. Neither stops the
    // landing when it fails.
    let link = super::publish::on_pr(home, repo, item, &pr);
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
        if let Err(err) = edit_body(&pr, &body_with(link_in_body.as_deref())) {
            progress(&format!(
                "couldn't update {pr}'s description, so it lists last round's findings: {err:#}"
            ));
            if link.is_some() {
                super::publish::link_failed(home, repo, item, &err);
            }
        }
    } else if link.is_some() {
        // A new pull request's body is edited once, now that the comment it links to exists.
        if let Err(err) = edit_body(&pr, &body_with(link.as_deref())) {
            super::publish::link_failed(home, repo, item, &err);
        }
    }
    // CI must be green before landing; a red CI is a failed check, not a merge.
    if ci == CiMode::None {
        progress(&format!("opened {pr}; the repository has no CI, landing"));
    } else {
        progress(&format!("opened {pr}; waiting for CI"));
        // A red CI is the builder's to fix, like a failed check: the pull request stays open
        // and the next round pushes to it.
        if let Err(err) = wait_for_ci(repo, &pr, ci_wait) {
            // `stop now` ended the wait: the run stops, and the next one resumes the item.
            if stopped(&err) {
                return Err(err);
            }
            if let Some(late) = err.downcast_ref::<CiTimedOut>() {
                let question = late.to_string();
                return Ok(Landing::Escalate(question));
            }
            // Only a failed check, or checks that never start because the default branch moved
            // on (GitHub runs none on a conflicting pull request), is the builder's to fix. A
            // `gh` or network error, or a repository whose workflows never run, is not.
            let err = match err.downcast_ref::<CiFailed>() {
                Some(failed) => failed.0.clone(),
                None => {
                    let text = format!("{err:#}");
                    let never_started = text.contains("no CI checks appeared");
                    if !(never_started && default_branch_moved(repo, &target.branch, judged)) {
                        let question = format!(
                            "CI did not report on {pr}, so Paja did not land it:\n\n{text}"
                        );
                        return Ok(Landing::Escalate(question));
                    }
                    text
                }
            };
            let mut why = format!(
                "CI failed on {pr}, so Paja did not land it. CI runs on GitHub's machines, which \
                 differ from this one (no git identity, a fresh checkout, other temp folders), so \
                 fix the cause so the change passes there too:\n\n{err}"
            );
            if let Some(log) = failed_log(repo, &err) {
                why.push_str(&format!("\n\nThe end of the failed job's log:\n\n{log}"));
            }
            return Ok(Landing::Retry(why));
        }
    }
    // Free the worktree first: gh deletes the local branch too, which git refuses while a
    // worktree has it checked out.
    ahjo::remove(home, &env.name, true)?;
    if let Err(err) = run_gh(repo, &["pr", "merge", &pr, merge_flag, "--delete-branch"]) {
        let text = format!("{err:#}").to_lowercase();
        // Whether GitHub refused it is asked of GitHub, not read from the error's wording.
        if let Some(why) = merge_refused(repo, &item.repo, merge_flag) {
            let question =
                format!("GitHub refused to merge {pr} with `{merge_flag}`:\n\n{err:#}\n\n{why}");
            return Ok(Landing::Ask {
                question,
                happened: format!(
                    "Paja built, checked and reviewed the change and CI passed on {pr}, but \
                     GitHub refused the merge."
                ),
                option: None,
            });
        }
        // The default branch moved again after the catch-up. The branch is kept; the person
        // can queue the item again and Paja merges the new tip in.
        if text.contains("conflict") || text.contains("not mergeable") {
            let question = format!(
                "{pr} no longer merges: the default branch moved while the review and CI ran, so \
                 Paja did not land it:\n\n{err:#}\n\nAnswer that it should try again and Paja \
                 will merge the new tip into the branch and check it again."
            );
            return Ok(Landing::Ask {
                question,
                happened: format!(
                    "Paja built, checked and reviewed the change and CI passed on {pr}, but the \
                     default branch moved on before the merge."
                ),
                option: Some(
                    "Try again: merge the new tip into the branch and check it again.".to_string(),
                ),
            });
        }
        // Only a hint on top of the error, for a repository with no CI: the wording is enough.
        if ci == CiMode::None && text.contains("status check") {
            return Err(err).with_context(|| {
                format!(
                    "{gh} pr merge {pr}: {CI_FILE} is `none`, but the default branch's protection \
                     still requires status checks; remove that requirement, or put `required` in \
                     {CI_FILE} and add a workflow"
                )
            });
        }
        return Err(err).with_context(|| {
            format!(
                "{gh} pr merge {pr} failed; unless gh's message says why (a network error, a \
                 conflict), check that the token `{gh} auth status` shows may write to {}, and \
                 the default branch's protection rules",
                item.repo
            )
        });
    }
    // Merged: from here nothing may turn this into an escalation.
    let _ = jono::set_status(home, &item.repo, item.number, Status::Landed, Some(&pr));
    // What the landing shows on a dashboard: best effort, since the merge is done either way.
    let merge_commit = run_gh(
        repo,
        &[
            "pr",
            "view",
            &pr,
            "--json",
            "mergeCommit",
            "--jq",
            ".mergeCommit.oid",
        ],
    )
    .ok()
    .map(|oid| oid.trim().to_string())
    .filter(|oid| (7..=64).contains(&oid.len()) && oid.chars().all(|c| c.is_ascii_hexdigit()));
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
            "repo": item.repo, "number": item.number, "pr": pr, "rounds": rounds,
            "merge_commit": merge_commit, "checks_passed": checks_passed,
        }),
    );
    progress(&format!("landed #{} ({pr})", item.number));
    // The record's last edit shows the landing.
    let _ = super::publish::on_pr(home, repo, item, &pr);
    Ok(Landing::Done(RunReport::Landed {
        number: item.number,
        pr,
        rounds,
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

/// The last lines of the first failed job's log that `gh pr checks` linked to, if `gh` can
/// read it.
fn failed_log(repo: &Path, checks: &str) -> Option<String> {
    const LINES: usize = 60;
    let job = checks.split("/job/").nth(1)?;
    let job: String = job.chars().take_while(char::is_ascii_digit).collect();
    if job.is_empty() {
        return None;
    }
    let log = run_gh(repo, &["run", "view", "--job", &job, "--log-failed"]).ok()?;
    let lines: Vec<&str> = log.lines().collect();
    let tail = lines[lines.len().saturating_sub(LINES)..].join("\n");
    (!tail.trim().is_empty()).then_some(tail)
}

/// Why GitHub won't let the signed-in `gh` account merge with `flag` in `repo`, asked after a
/// merge failed: its permission there is below write, or the method is now off. None when
/// GitHub shows neither, or `gh` can't say, so the failure is an error instead.
fn merge_refused(checkout: &Path, repo: &str, flag: &str) -> Option<String> {
    let out = run_gh(
        checkout,
        &[
            "repo",
            "view",
            "--json",
            "viewerPermission,squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed",
        ],
    )
    .ok()?;
    let v: Value = serde_json::from_str(&out).ok()?;
    merge_refusal(&v, repo, flag)
}

/// [`merge_refused`]'s reading of `gh repo view`'s answer `v`. A field it leaves out says
/// nothing.
fn merge_refusal(v: &Value, repo: &str, flag: &str) -> Option<String> {
    if let Some(permission) = v["viewerPermission"].as_str().filter(|p| !p.is_empty()) {
        if !matches!(permission, "ADMIN" | "MAINTAIN" | "WRITE") {
            return Some(format!(
                "The signed-in `gh` account has {permission} permission on {repo}, and merging \
                 needs write access. Give it write access (or sign `gh` in as an account that \
                 has it), then answer that it is changed."
            ));
        }
    }
    let methods = [
        (SQUASH, "squashMergeAllowed", "squash merging"),
        (REBASE, "rebaseMergeAllowed", "rebase merging"),
        (MERGE, "mergeCommitAllowed", "merge commits"),
    ];
    let off = |key: &str| v[key].as_bool() == Some(false);
    let (_, key, name) = methods.iter().find(|(f, ..)| *f == flag)?;
    if !off(key) {
        return None;
    }
    if methods.iter().all(|(_, key, _)| off(key)) {
        return Some(no_merge_method(repo));
    }
    Some(format!(
        "{repo} doesn't allow {name} now. Answer to land it with a method {repo} allows; the \
         next run picks one."
    ))
}

/// The question for a repository whose settings leave Paja no way to merge.
fn no_merge_method(repo: &str) -> String {
    format!(
        "Paja can't land this change: {repo} allows no merge method Paja can use. Under \
         Settings > General > Pull Requests, allow squash merging (preferred), rebase merging \
         or merge commits, and make sure the signed-in `gh` account may merge there, then \
         answer that it is changed."
    )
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
    follow_ups::comment_on_issue(home, repo, item.number, &body)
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
/// Checks that failed are a [`CiFailed`], read from `gh pr checks --json` rather than from the
/// watch's text, which is clipped to its last 4000 bytes and can lose the failed row. Only the
/// `fail` bucket counts: a cancelled check (`cancel` bucket) is not the code's fault, so it is
/// an ordinary error and escalates.
fn wait_for_ci(repo: &Path, pr: &str, minutes: u64) -> Result<()> {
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
    let gh = crate::gh::program();
    let args = ["pr", "checks", pr, "--watch", "--fail-fast"];
    loop {
        let mut cmd = crate::platform::command(&gh);
        cmd.env("GH_PROMPT_DISABLED", "1")
            .current_dir(repo)
            .args(args)
            .stdin(std::process::Stdio::null());
        let ended =
            crate::platform::output_until_stopped_or(&mut cmd, deadline).with_context(|| {
                format!("running `{gh}` (install the GitHub CLI and run `gh auth login`)")
            })?;
        if ended.timed_out {
            // The table is on stdout; stderr's lines would run into it.
            let table = clip(String::from_utf8_lossy(&ended.output.stdout).trim());
            return Err(still_going(pr, limit, minutes, &table).into());
        }
        if ended.output.status.success() {
            return Ok(());
        }
        let err = format!("`{gh} {}` failed: {}", args.join(" "), tail(&ended.output));
        if !err.contains("no checks reported") {
            let failed = run_gh(repo, &["pr", "checks", pr, "--json", "name,bucket,link"])
                .ok()
                .map(|json| failed_checks(&json))
                .unwrap_or_default();
            if !failed.is_empty() {
                return Err(CiFailed(failed).into());
            }
            bail!(err);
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

/// At least one check failed: one row per failed check, with its job link. The builder's to fix.
#[derive(Debug)]
struct CiFailed(String);

impl std::fmt::Display for CiFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CiFailed {}

/// One row (`name`, `fail`, `link`) per check in `json` (the output of `gh pr checks --json
/// name,bucket,link`) whose bucket is `fail`.
fn failed_checks(json: &str) -> String {
    let Ok(serde_json::Value::Array(checks)) = serde_json::from_str::<serde_json::Value>(json)
    else {
        return String::new();
    };
    checks
        .iter()
        .filter(|c| c["bucket"] == "fail")
        .map(|c| {
            format!(
                "{}\tfail\t{}",
                c["name"].as_str().unwrap_or("check"),
                c["link"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The question for CI on `pr` still going after `limit`, with the checks as `gh` last showed
/// them.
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
    let checks = last_table(checks);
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

/// The last table in `gh pr checks --watch`'s output: without a terminal it prints the whole
/// table again at each refresh, with a blank line between them.
fn last_table(output: &str) -> &str {
    output
        .trim()
        .rsplit("\n\n")
        .map(str::trim)
        .find(|table| !table.is_empty())
        .unwrap_or_default()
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

/// `body` cut to at most `limit` characters, ending "(cut short)" when it was longer.
fn cut_short(body: String, limit: usize) -> String {
    if body.chars().count() <= limit {
        return body;
    }
    let cut = "\n\n(cut short)";
    let mut kept: String = body.chars().take(limit - cut.chars().count()).collect();
    kept.push_str(cut);
    kept
}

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
    fn a_merge_refusal_is_read_from_github_s_settings() {
        use serde_json::json;
        let why = |v: serde_json::Value, flag: &str| super::merge_refusal(&v, "o/r", flag);
        // Write access and the method allowed: not a refusal, whatever the error said.
        let fine = json!({"viewerPermission": "WRITE", "squashMergeAllowed": true});
        assert_eq!(why(fine, super::SQUASH), None);
        // Fields gh leaves out say nothing.
        assert_eq!(why(json!({}), super::SQUASH), None);
        for permission in ["READ", "TRIAGE"] {
            let v = json!({ "viewerPermission": permission });
            let text = why(v, super::SQUASH).unwrap();
            assert!(
                text.contains(&format!("has {permission} permission on o/r")),
                "{text}"
            );
        }
        // The method Paja chose was switched off, but another is still on: an answer is enough.
        for (flag, key, name) in [
            (super::SQUASH, "squashMergeAllowed", "squash merging"),
            (super::REBASE, "rebaseMergeAllowed", "rebase merging"),
            (super::MERGE, "mergeCommitAllowed", "merge commits"),
        ] {
            let v = json!({ "viewerPermission": "ADMIN", key: false });
            let text = why(v, flag).unwrap();
            assert!(
                text.contains(&format!("doesn't allow {name} now")),
                "{text}"
            );
            assert!(text.contains("the next run picks one"), "{text}");
        }
        // All three off: the setting to change.
        let none = json!({"squashMergeAllowed": false, "rebaseMergeAllowed": false,
                          "mergeCommitAllowed": false});
        assert!(why(none, super::REBASE)
            .unwrap()
            .contains("allow squash merging"));
        // An empty permission says nothing either.
        assert_eq!(why(json!({"viewerPermission": ""}), super::SQUASH), None);
        // Another method being off says nothing about this one.
        let v = json!({"viewerPermission": "ADMIN", "rebaseMergeAllowed": false});
        assert_eq!(why(v, super::SQUASH), None);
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
    fn the_timeout_question_shows_only_the_last_table_in_a_fence_it_cannot_end() {
        let watched = "Refreshing checks status every 10 seconds.\n\ncheck\tpending\t0\n\n\
                       check\tpending\t10s\nlint\tpass\t5s\n";
        assert_eq!(
            super::last_table(watched),
            "check\tpending\t10s\nlint\tpass\t5s"
        );
        assert_eq!(super::last_table("  \n"), "");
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

    #[test]
    fn a_body_past_the_limit_is_cut_to_it_by_characters() {
        let body = "ä".repeat(100);
        let cut = super::cut_short(body.clone(), 50);
        assert_eq!(cut.chars().count(), 50);
        assert!(cut.ends_with("\n\n(cut short)"));
        assert!(cut.starts_with("ää"));
        assert_eq!(super::cut_short(body.clone(), 100), body);
    }
}
