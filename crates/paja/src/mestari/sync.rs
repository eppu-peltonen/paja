//! The queue's sync as Paja runs it: Jono's sync, then Posti's notice of each labelled issue it
//! left out for the first time because its author can't write to the repository. `paja work
//! sync`, its MCP tool, Paja Desk and every run sync this way.
//!
//! Used by: `mod`, `pool`.

use std::path::Path;

use anyhow::{Context, Result};

use super::progress::progress;
use super::repo_settings;
use super::vcs::{fetch_tip, read_from_base};
use crate::ahjo::Env;
use crate::home::Home;
use crate::jono::{self, SyncReport};

mod next_milestone;

/// Sync Jono for the checkout `checkout` (see [`jono::sync`]) and tell the person of the issues
/// it left out.
pub fn sync(home: &Home, checkout: &Path) -> Result<SyncReport> {
    let before = crate::ahjo::list(home)?;
    let report = jono::sync(home, checkout)?;
    free_builds(home, checkout, &before, &report.freed);
    crate::posti::not_trusted(home, checkout, &report);
    Ok(report)
}

/// Sync Jono for the checkout `repo` with the default branch's `labels` and `queue` rules, as a
/// run does, then report it as [`synced`] does. Returns the repository's name (`owner/name`).
pub(super) fn sync_run(
    home: &Home,
    repo: &Path,
    labels: &jono::Labels,
    queue: &jono::QueueRules,
) -> Result<String> {
    let before = crate::ahjo::list(home)?;
    let report = jono::sync_with(home, repo, Some(labels), Some(queue))?;
    free_builds(home, repo, &before, &report.freed);
    Ok(synced(home, repo, labels, report))
}

/// Remove at once the build directories and temporary folders, in the sandbox `checkout`'s steps
/// run in, of the environments a sync just freed (`freed`, their names; `before`, the
/// environments as they were before it), as a run's own removals do (`item_env.rs`). Nothing
/// when no sandbox is there (the host, or none started yet): the hourly prune is left.
fn free_builds(home: &Home, checkout: &Path, before: &[Env], freed: &[String]) {
    if freed.is_empty() {
        return;
    }
    let choice = crate::sandbox::chosen();
    let Some(sandbox) = super::agent::running_sandbox(home, checkout, &choice) else {
        return;
    };
    for env in before.iter().filter(|env| freed.contains(&env.name)) {
        sandbox.worktree_removed(&env.path);
    }
}

/// Sync Jono for the repository of the checkout `repo` as a run does before it claims: with the
/// labels and queue rules on the fetched default branch, never on a repository whose git
/// configuration was tampered with. Returns the repository's name (`owner/name`).
pub fn sync_queue(home: &Home, repo: &Path) -> Result<String> {
    Ok(sync_queue_on(home, repo)?.0)
}

/// [`sync_queue`], with the commit of the default branch's tip it fetched, so a caller can read
/// main's configuration from that commit, as the sync read its labels and queue rules, without
/// another `gh repo view` or fetch.
pub fn sync_queue_on(home: &Home, repo: &Path) -> Result<(String, String)> {
    let repo = std::path::absolute(repo)?;
    let target = repo_settings(home, &repo)?;
    let branch = target.branch.as_str();
    let base = fetch_tip(&repo, branch).with_context(|| {
        format!(
            "fetching origin/{branch}; check the network and that `origin` is the GitHub \
             repository"
        )
    })?;
    let labels =
        jono::Labels::parse(&read_from_base(&repo, &base, jono::LABELS_FILE)?.unwrap_or_default())?;
    let queue = jono::QueueRules::parse(
        &read_from_base(&repo, &base, jono::QUEUE_FILE)?.unwrap_or_default(),
    )?;
    Ok((sync_run(home, &repo, &labels, &queue)?, base))
}

/// The repository a run's sync of the checkout `repo` was of, after telling on stderr which
/// environments of closed, parked items it freed or kept and why, since a run prints no sync
/// report, telling the person of the issues it left out, and filing the next milestone of a
/// plan made by Mestari's interview once it is due (with the work label of `labels`).
fn synced(home: &Home, repo: &Path, labels: &jono::Labels, report: SyncReport) -> String {
    next_milestone::file_due(home, repo, &report.repo, labels);
    for env in &report.freed {
        progress(&format!("freed {env}: its parked item's issue was closed"));
    }
    for kept in &report.kept {
        progress(&format!("kept {}: {}", kept.env, kept.why));
    }
    for skipped in &report.not_trusted {
        progress(&format!(
            "#{} is labelled but isn't work: its author can't write to the repository; if you \
             trust it, run `{}`",
            skipped.number, skipped.fix
        ));
    }
    crate::posti::not_trusted(home, repo, &report);
    report.repo
}
