//! A run's part in a plan made by Mestari's interview: after the queue's sync, when every filed
//! issue of the current milestone is closed, the next milestone's items are filed with the work
//! label (`interview::file_next_milestone`), and `docs/plan.md`'s Milestones section, with their
//! numbers beside them, goes to the default branch in a pull request of its own. Nothing waits
//! for the person. A failure here never stops the run: it is told on stderr, and the next run
//! files what is still missing.
//!
//! Used by: `sync`'s `synced`, for the one-shot run, `--every` and the pool alike.

use std::path::Path;

use anyhow::{Context, Result};

use crate::forge::{Forge, GhForge, NewPullRequest};
use crate::home::Home;
use crate::jono::Labels;
use crate::mestari::interview::{self, NextMilestone};
use crate::mestari::progress::progress;
use crate::mestari::vcs::{fetch_tip, git, read_from_base};

/// Where the plan of a made project is kept in it.
const PLAN_FILE: &str = "docs/plan.md";

/// File the next milestone of the plan of `name` (`owner/name`, the checkout `repo`'s), when one
/// is due, and open the pull request that updates its plan; on failure, say so on stderr.
pub(super) fn file_due(home: &Home, repo: &Path, name: &str, labels: &Labels) {
    if let Err(err) = try_file_due(home, repo, name, labels) {
        progress(&format!(
            "filing the next milestone of {name}'s plan stopped: {err:#}; the next `paja run` \
             files what is missing"
        ));
    }
}

fn try_file_due(home: &Home, repo: &Path, name: &str, labels: &Labels) -> Result<()> {
    let ok = crate::ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let Some(next) = interview::file_next_milestone(home, &forge, name, &labels.work)? else {
        return Ok(());
    };
    let numbers: Vec<String> = next
        .issues
        .iter()
        .map(|i| format!("#{}", i.number))
        .collect();
    progress(&format!(
        "filed milestone {} of {}'s plan: {}",
        next.milestone,
        next.project,
        numbers.join(", ")
    ));
    let url = plan_pull_request(home, repo, &forge, &next)?;
    progress(&format!(
        "{PLAN_FILE} with milestone {}: {url}",
        next.milestone
    ));
    Ok(())
}

/// Push `docs/plan.md` with `next`'s Milestones section to a branch of its own, made from the
/// default branch's tip in a worktree under the home that is gone afterwards, and open its pull request.
fn plan_pull_request(
    home: &Home,
    repo: &Path,
    forge: &impl Forge,
    next: &NextMilestone,
) -> Result<String> {
    let target = forge.settings()?.branch;
    let base = fetch_tip(repo, &target)?;
    let doc = read_from_base(repo, &base, PLAN_FILE)?.unwrap_or_default();
    let text = interview::with_milestones(&doc, &next.section);
    let branch = format!("paja/plan-milestone-{}", next.milestone);
    // Under the home, named for the branch: one left over by a run that stopped is replaced.
    let work = home
        .root()
        .join("plan-worktrees")
        .join(format!("{}-{}", next.project, next.milestone));
    let _ = git(
        repo,
        &["worktree", "remove", "--force", &work.display().to_string()],
    );
    let _ = std::fs::remove_dir_all(&work);
    let _ = git(repo, &["worktree", "prune"]);
    let path = work.display().to_string();
    git(repo, &["worktree", "add", "-q", "--detach", &path, &base])?;
    let pushed = commit_and_push(&work, &text, &branch, next.milestone);
    let _ = git(repo, &["worktree", "remove", "--force", &path]);
    pushed?;
    let body = format!(
        "Every issue of milestone {} of the plan is closed, so Paja filed milestone {}'s items: \
         {}. This updates the Milestones section of `{PLAN_FILE}` with their numbers.",
        next.milestone - 1,
        next.milestone,
        next.issues
            .iter()
            .map(|i| format!("#{}", i.number))
            .collect::<Vec<_>>()
            .join(", ")
    );
    forge.create_pull_request(&NewPullRequest {
        base: &target,
        head: &branch,
        title: &format!("Plan: milestone {} filed", next.milestone),
        body: &body,
    })
}

fn commit_and_push(work: &Path, text: &str, branch: &str, milestone: usize) -> Result<()> {
    let file = work.join(PLAN_FILE);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&file, text).with_context(|| format!("writing {}", file.display()))?;
    git(work, &["add", PLAN_FILE])?;
    let message = format!("Plan: milestone {milestone} filed");
    git(work, &["commit", "-q", "-m", &message])?;
    let refspec = format!("HEAD:refs/heads/{branch}");
    git(work, &["push", "-q", "--force", "origin", &refspec])
        .with_context(|| format!("pushing {branch}; check the `origin` remote"))?;
    Ok(())
}
