//! The round's configuration: what the default branch says every item of a pass is built and
//! judged by, read and checked once before an item is claimed. The standard comes from Leima's
//! reader (`leima::kaava::read`); Paja's own files (`.paja/models`, `.paja/ci`, `.paja/open`) are
//! read beside it.

use std::path::Path;

use anyhow::{bail, Result};
use leima::kaava::File;

use super::{detect, models_on, open_on, read_from_base, CiMode, Models, Sessions, CI_FILE};
use crate::forge::RepoSettings;
use crate::home::Home;

/// Vasara's check commands, the high-risk paths and the model per role, as the default branch
/// has them.
pub(super) struct Config {
    pub(super) ci: CiMode,
    /// How long to wait for a pull request's CI, in minutes.
    pub(super) ci_wait: u64,
    pub(super) checks: Vec<String>,
    /// Vasara's structure rules (`.paja/structure`), none when the file is missing.
    pub(super) structure: Vec<crate::structure::Rule>,
    /// Where the structure rules are read from (`.paja/structure` or `.leima/structure`).
    pub(super) structure_file: String,
    pub(super) high_risk: Vec<String>,
    /// The safety boundary's path prefixes (`.paja/boundary`), none when the file is missing.
    pub(super) boundary: Vec<String>,
    pub(super) models: Models,
    pub(super) commands: crate::hook::Commands,
    pub(super) target: RepoSettings,
    /// How much of each agent session is published (`.paja/open`).
    pub(super) open: Sessions,
}

/// Read and check the default branch's configuration once, before an item is claimed: a
/// mistake there is one fix on that branch, so it stops the pass instead of parking every item
/// in turn.
pub(super) fn read_config(
    home: &Home,
    name: &str,
    repo: &Path,
    base: &str,
    target: RepoSettings,
) -> Result<Config> {
    let branch = target.branch.as_str();
    let kaava = leima::kaava::read(repo, base, branch)?;
    if !kaava.has(File::Checks) {
        bail!(detect::not_set_up(branch));
    }
    if kaava.checks.is_empty() {
        // An empty gate would pass everything; that is never what the branch meant.
        bail!(
            "{} on {branch} has no commands; add the check commands there",
            kaava.path(File::Checks)
        );
    }
    let structure_file = kaava.path(File::Structure);
    let leima::kaava::Kaava {
        checks,
        structure,
        high_risk,
        boundary,
        commands,
        ..
    } = kaava;
    let models = models_on(home, name, repo, base, branch)?;
    let (ci, ci_wait) = CiMode::parse(read_from_base(repo, base, CI_FILE)?.as_deref(), branch)?;
    let open = open_on(repo, base, branch)?;
    Ok(Config {
        ci,
        ci_wait,
        checks,
        structure,
        structure_file,
        high_risk,
        boundary,
        models,
        commands,
        target,
        open,
    })
}
