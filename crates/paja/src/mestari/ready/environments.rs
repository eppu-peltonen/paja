//! The check for environments left over from closed items.

use std::path::Path;

use anyhow::Result;

use super::{ok, warning, Check, ENVIRONMENTS};
use crate::{ahjo, home::Home, jono};

/// Environments whose work item's issue was closed: a parked item keeps its environment (so the
/// builder's edits survive the question), and one with uncommitted changes is kept when its
/// issue is closed instead of answered. An item still marked active counts once no run holds
/// it (the run crashed or was killed). An item from a log written before items carried their
/// repository, or of the repository whose checkout `repo` is in, matches the `work-<n>`
/// environment of its number made there, as releases before names carried the repository did.
pub(super) fn left_over_environments(home: &Home, repo: &Path) -> Check {
    let name = ENVIRONMENTS;
    let found = (|| -> Result<Vec<String>> {
        let events = home.events().read_all()?;
        let envs = ahjo::replay(&events)?;
        // Made in this checkout: the check may run from a folder inside it.
        let checkout = jono::checkout_top(repo)?;
        let here = |env: &ahjo::Env| jono::same_dir(&env.repo, &checkout);
        // A `work-<n>` is the item's only when the log shows the item last ran there.
        let ours = |item: &jono::WorkItem| {
            item.repo.is_empty() || jono::ran_in_work_n(&events, &item.repo, item.number)
        };
        let mut left = Vec::new();
        for item in jono::replay(&events, "")?.values() {
            if item.open {
                continue;
            }
            // An item from before items carried their repository can't be held by a run, which
            // records the repository first.
            if item.status == jono::Status::Active
                && !item.repo.is_empty()
                && home.run_held(&item.repo, item.number)?
            {
                continue;
            }
            if !item.repo.is_empty() && envs.contains_key(&item.env_name()) {
                left.push(item.env_name());
            }
            // Releases before names carried the repository named an item's environment
            // `work-<n>`: the item's when it was made in this checkout and the log shows the item
            // last ran there (or the log names no repository).
            let plain = format!("work-{}", item.number);
            if envs.get(&plain).is_some_and(&here) && ours(item) {
                left.push(plain);
            }
        }
        left.sort();
        left.dedup();
        Ok(left)
    })();
    match found {
        Ok(left) if left.is_empty() => ok(name, "none is left over from a closed item"),
        Ok(left) => warning(
            name,
            format!(
                "{} left over from closed items, still holding worktrees and ports: {}",
                if left.len() == 1 {
                    "1 environment is"
                } else {
                    "environments are"
                },
                left.join(", ")
            ),
            format!(
                "if the work isn't needed, run {}; it keeps the branch, and refuses while the \
                 worktree has uncommitted changes (add --force to discard them)",
                left.iter()
                    .map(|env| format!("`paja env remove {env}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        Err(err) => warning(
            name,
            format!("couldn't check: {err:#}"),
            format!("check {}", home.root().display()),
        ),
    }
}
