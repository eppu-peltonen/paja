//! What a round reaches besides its branch ([`Vcs`]) and its agents (the `Agent` trait):
//! Vasara's checks, which run the branch's code where the step's agents run, and GitHub, where
//! the item's claim is renewed and the change lands. [`Live`] is the real one; the round tests
//! use one that starts nothing.
//!
//! Used by: `mod`.

use std::path::Path;

use anyhow::Result;

use super::checks::run_checks;
use super::land::{land, Landing};
use super::vcs::Vcs;
use super::{Config, Scene};
use crate::forge::GhForge;
use crate::home::Home;

/// What lands: in round `rounds`, the commit `judged`, with the default branch's configuration
/// (merge methods, CI) and the findings it lands without (`unsettled`).
pub(super) struct ToLand<'a> {
    pub(super) rounds: u32,
    pub(super) judged: &'a str,
    pub(super) config: &'a Config,
    pub(super) unsettled: &'a [String],
}

/// Where the round's checks run and its change lands.
pub(super) trait World {
    /// Run Vasara's check commands in the worktree `dir`: the first failure's command and
    /// output, or None when every one passed.
    fn run_checks(&self, dir: &Path, checks: &[String]) -> Result<Option<String>>;
    /// Renew this factory's claim on the item `number` of the checkout `repo` on GitHub.
    fn renew_claim(&self, home: &Home, repo: &Path, number: u64) -> Result<()>;
    /// Push the change, open its pull request, wait for CI and merge it. A tamper stop is a
    /// landing error like any other.
    fn land(&self, scene: &Scene, vcs: &dyn Vcs, change: &ToLand) -> Result<Landing>;
}

/// The checks in the sandbox in use, and GitHub through `gh`.
pub(super) struct Live;

impl World for Live {
    fn run_checks(&self, dir: &Path, checks: &[String]) -> Result<Option<String>> {
        run_checks(dir, checks)
    }

    fn renew_claim(&self, home: &Home, repo: &Path, number: u64) -> Result<()> {
        crate::jono::renew_claim(home, repo, number)
    }

    fn land(&self, scene: &Scene, vcs: &dyn Vcs, change: &ToLand) -> Result<Landing> {
        let ok = crate::ahjo::untampered(scene.home, scene.repo)?;
        let forge = GhForge::new(scene.home, &ok);
        let ToLand {
            rounds,
            judged,
            config,
            unsettled,
        } = *change;
        land(scene, &forge, vcs, rounds, judged, config, unsettled)
    }
}
