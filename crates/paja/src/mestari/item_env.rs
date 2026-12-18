//! The Ahjo environment an item's run works in: the one an earlier run left, or a fresh one on
//! the item's branch, and freeing it after an error or once the item ends.

use std::path::Path;

use anyhow::{bail, Context, Result};

use super::progress::progress;
use super::vcs::{branch_exists, checked_out_in_a_worktree, on_branch, rename_branch};
use crate::ahjo::{self, CreateOptions, Env};
use crate::home::Home;
use crate::jono::{self, WorkItem};

/// Free the item's environment `env` once the item landed or was parked: its worktree and
/// ports, and at once, not an hour later with the prune, its build directory and temporary
/// folder in the sandbox in use. The branch keeps the work.
pub(super) fn free(home: &Home, env: &Env) -> Result<Env> {
    remove(home, &env.name, true)
}

/// Remove the item's environment `name` (`force`: uncommitted changes too), and then at once
/// its build directory and temporary folder in the sandbox in use. Every removal of an item's
/// environment in a run goes through here; the one a sync makes for a closed, parked item does
/// the same in `sync.rs`. So none leaves its build to the hourly prune.
fn remove(home: &Home, name: &str, force: bool) -> Result<Env> {
    let removed = ahjo::remove(home, name, force)?;
    crate::sandbox::current().worktree_removed(&removed.path);
    Ok(removed)
}

/// The environment an earlier run made for the item in `repo`, if there is one: the one named
/// by [`WorkItem::env_name`], else the `work-<n>` one that releases before repositories were
/// recorded made, so an item started before an upgrade keeps its branch and session.
pub(super) fn existing_environment(
    home: &Home,
    repo: &Path,
    item: &WorkItem,
) -> Result<Option<Env>> {
    let name = item.env_name();
    // The name holds only a short hash of the repository, so two repositories could in
    // principle share it; never run one's item in the other's worktree.
    let same = ahjo::same_repo;
    if let Ok(env) = ahjo::get(home, &name) {
        if !same(&env.repo, repo) {
            bail!(
                "environment {name} belongs to the repository at {}, not {}; two repositories \
                 got the same environment name, so remove it with `paja env remove {name}` \
                 if it is stale",
                env.repo.display(),
                repo.display()
            );
        }
        return Ok(Some(env));
    }
    // `work-<n>` carries no repository, so it is this item's only if it was made in `repo`.
    let legacy = format!("work-{}", item.number);
    Ok(ahjo::get(home, &legacy)
        .ok()
        .filter(|env| same(&env.repo, repo)))
}

/// Frees the environment a run that stopped on an error used: the item's, or the `work-<n>` it
/// resumed. One whose name another repository's environment holds is that repository's, and
/// stays. A `work-<n>` may hold uncommitted edits an older release's park kept (a builder's
/// question, a usage limit), so it is removed only when clean and on its branch (commits made on
/// a detached HEAD would be lost), and kept with a line saying why otherwise. Its branch stays
/// either way, for the next run to resume.
pub(super) fn free_after_error(home: &Home, repo: &Path, item: &WorkItem) {
    match existing_environment(home, repo, item) {
        Ok(Some(env)) => {
            let legacy = env.name == format!("work-{}", item.number);
            let fix = format!(
                "commit or clear the changes there, or run `paja env remove {} --force` to \
                 discard them",
                env.name
            );
            if legacy && !on_branch(&env.path, &env.branch) {
                progress(&format!(
                    "kept the environment {}: its worktree {} isn't on {}; {fix}",
                    env.name,
                    env.path.display(),
                    env.branch
                ));
                return;
            }
            if let Err(err) = remove(home, &env.name, !legacy) {
                progress(&format!(
                    "kept the environment {}: {err:#}; {fix}",
                    env.name
                ));
            }
        }
        Ok(None) => {}
        Err(err) => progress(&format!("kept the environment: {err:#}")),
    }
}

/// A fresh environment for the item, branched from the base. A branch kept from an earlier
/// run of the same item is resumed, so its work isn't thrown away: the item's own, else the
/// `paja/work-<n>` of a `work-<n>` environment an older release made and something removed
/// since (a sync freeing a closed item, `paja env remove`), which is renamed to the item's own
/// unless [`legacy_left_behind`] says it isn't the item's.
/// The flag says whether the branch (and so the work on it) was kept from an earlier run, as
/// opposed to made again from the base.
pub(super) fn environment(
    home: &Home,
    repo: &Path,
    base: &str,
    item: &WorkItem,
) -> Result<(Env, bool)> {
    let name = item.env_name();
    if let Some(env) = existing_environment(home, repo, item)? {
        return Ok((env, true));
    }
    let kept = |branch: &str| branch_exists(repo, branch);
    let own = format!("paja/{name}");
    let legacy = format!("paja/work-{}", item.number);
    // The old branch becomes the item's own, so it is carried over once: a later run (after a
    // landing deleted the own branch, say) never finds work that already landed there. The
    // builder session of the `work-<n>` run isn't resumed: it is recorded on the old branch, and
    // it worked in the old worktree's path anyway.
    let resume = kept(&own)
        || (kept(&legacy)
            && match legacy_left_behind(home, repo, item, &legacy)? {
                None => {
                    rename_branch(repo, &legacy, &own)
                        .with_context(|| format!("renaming {legacy} to {own} to resume it"))?;
                    true
                }
                Some(why) => {
                    progress(&format!(
                        "not resuming {legacy}: {why}; starting fresh (the branch is kept: merge \
                         it into {own} if it holds this item's work)"
                    ));
                    false
                }
            });
    let base = if resume { None } else { Some(base) };
    let env = ahjo::create(
        home,
        CreateOptions {
            name: &name,
            repo,
            base,
        },
    )?;
    Ok((env, resume))
}

/// Why the `paja/work-<n>` branch an older release left in `repo` isn't the item's to carry
/// over, or None when it is. It is the item's only when the log shows it: a run of the item
/// started in the `work-<n>` environment, no run of the item landed after that, and no other
/// item's run started in a `work-<n>` since (see [`jono::ran_in_work_n`]). It is also left when a
/// `work-<n>` environment still exists (made from another checkout, or from a repository that
/// has moved, as the caller already checked) or a worktree has the branch checked out (a
/// person, or a worktree no environment records).
fn legacy_left_behind(
    home: &Home,
    repo: &Path,
    item: &WorkItem,
    legacy: &str,
) -> Result<Option<String>> {
    let number = item.number;
    let plain = format!("work-{number}");
    if let Ok(env) = ahjo::get(home, &plain) {
        return Ok(Some(format!(
            "environment {plain} belongs to the repository at {}, not {}",
            env.repo.display(),
            repo.display()
        )));
    }
    if checked_out_in_a_worktree(repo, legacy)? {
        return Ok(Some(format!(
            "a worktree has it checked out (see `git -C {repo} worktree list`; if its folder is \
             gone, `git -C {repo} worktree prune` frees the branch)",
            repo = repo.display()
        )));
    }
    let events = home.events().read_all()?;
    if !jono::ran_in_work_n(&events, &item.repo, number) {
        return Ok(Some(format!(
            "the log shows no unlanded run of #{number} in {plain} as the latest run there"
        )));
    }
    Ok(None)
}
