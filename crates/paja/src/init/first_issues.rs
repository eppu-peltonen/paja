//! The first milestone of a project made from a plan (`paja project make`), filed by `paja init
//! --connect` on the repository it just connected: its items in build order, each with the work
//! label and a `Depends on` line naming the real numbers of the issues it needs, each recorded as
//! filed (`interview.filed`) before the next is filed, so a second connect after a failure files
//! only what is missing and never one twice. Once every one is filed, the project is recorded as
//! connected (`interview.connected`), and a run files each next milestone when the one before it
//! is done (`interview::file_next_milestone`).

use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::forge::Forge;
use crate::home::Home;
use crate::mestari::interview;
pub use crate::mestari::interview::FiledIssue;

/// File the first milestone of the plan of the project in `dir`, made by `paja project make`, on
/// `forge`, the repository `repo` just connected, with the work label `work`: every one of its
/// items, in order, those filed before included. None filed, and an empty list, for a project no
/// interview made.
pub(super) fn file_plan(
    home: &Home,
    forge: &impl Forge,
    dir: &Path,
    repo: &str,
    work: &str,
) -> Result<Vec<FiledIssue>> {
    let Some(plan) = interview::of_project(home, dir)? else {
        return Ok(Vec::new());
    };
    let first = plan.milestones.first().map_or(0, |m| m.items.len());
    let filed = plan.filed.keys().filter(|at| at.milestone == 1).count();
    if filed < first {
        let asked = forge.repo_name()?;
        if !asked.eq_ignore_ascii_case(repo) {
            bail!(
                "`gh` in {} names {asked}, not {repo}, the repository just connected; set \
                 {repo} as the default with `gh repo set-default {repo}` there, then run `paja \
                 init --connect {repo}` again",
                dir.display()
            );
        }
        crate::mestari::progress(&format!(
            "init: filing the plan's first milestone on {repo}"
        ));
    }
    let issues = if plan.milestones.is_empty() {
        Vec::new()
    } else {
        plan.file(home, forge, work, 1).with_context(|| {
            format!("filing the plan's first milestone on {repo}; run `paja init --connect {repo}` again to file the rest")
        })?
    };
    interview::connected(home, &plan, repo)?;
    Ok(issues)
}
