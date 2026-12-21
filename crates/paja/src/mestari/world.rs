//! What a round reaches besides its branch ([`Vcs`]) and its agents (the `Agent` trait):
//! Vasara's checks, which run the branch's code where the step's agents run, and GitHub, where
//! the item's claim is renewed, its issue is read again, and the change lands. [`Live`] is the
//! real one; the round tests use one that starts nothing. [`with_room`] runs the checks again
//! when the sandbox's disk, not the change, failed them.
//!
//! Used by: `mod`.

use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, Result};

use super::checks::{run_checks, Failed, Verdict};
use super::decide::disk::{self, Next, Tried};
use super::land::{land, Landing};
use super::progress::progress;
use super::vcs::Vcs;
use super::{Config, Scene};
use crate::forge::GhForge;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::sandbox::Disk;

/// What lands: in round `rounds`, the commit `judged`, with the default branch's configuration
/// (merge methods, CI) and the findings it lands without (`unsettled`). A change `held` at the
/// safety boundary stops before the merge.
pub(super) struct ToLand<'a> {
    pub(super) rounds: u32,
    pub(super) judged: &'a str,
    pub(super) config: &'a Config,
    pub(super) unsettled: &'a [String],
    pub(super) held: bool,
}

/// Where the round's checks run and its change lands.
pub(super) trait World {
    /// Run Vasara's check commands in the worktree `dir`: the first failure's command and
    /// output, or None when every one passed.
    fn run_checks(&self, dir: &Path, checks: &[String]) -> Result<Option<Failed>>;
    /// Renew this factory's claim on the item `number` of the checkout `repo` on GitHub.
    fn renew_claim(&self, home: &Home, repo: &Path, number: u64) -> Result<()>;
    /// Fail, saying why, unless `item`'s issue still has an author who may write work and the
    /// title and text the run started from (see [`crate::jono::still_work`]).
    fn still_work(&self, home: &Home, repo: &Path, item: &WorkItem) -> Result<()>;
    /// Push the change, open its pull request, wait for CI and merge it. A tamper stop is a
    /// landing error like any other.
    fn land(&self, scene: &Scene, vcs: &dyn Vcs, change: &ToLand) -> Result<Landing>;
    /// The sandbox's disk, when it is Paja's to keep clear ([`crate::sandbox::Sandbox::disk`]).
    fn disk(&self) -> Option<Disk>;
    /// The free space on the sandbox's disk ([`crate::sandbox::Sandbox::free_space`]): cheap,
    /// where [`World::disk`] also measures the largest directories.
    fn free_space(&self) -> Option<u64>;
    /// Remove what is safe to remove from the sandbox's disk ([`crate::sandbox::Sandbox::prune`]).
    fn prune(&self);
    /// Wait `time` for space on the disk: an error when the run is stopped meanwhile.
    fn wait(&self, time: Duration) -> Result<()>;
}

/// What Vasara's checks found once the disk had room for them.
pub(super) enum Roomy {
    /// Their verdict.
    Judged(Verdict),
    /// The disk stayed full: its largest directories, each a path and its size in bytes.
    Full(Vec<(String, u64)>),
}

/// Judge a commit by Vasara's checks (`judge`) until a failure is not the full disk's
/// ([`disk::still_full`]): on a full disk the disk is pruned and the checks run again on the same commit, then
/// the run waits for space and runs them again once there is room, until [`disk::WAIT_LIMIT`].
/// None of it is a round or calls the builder, and a check is never counted as passed: past
/// the limit the disk [`Roomy::Full`] is the answer. Each run of the checks repeats a failed one
/// once of its own ([`super::checks::judge`]).
pub(super) fn with_room(
    world: &dyn World,
    mut judge: impl FnMut() -> Result<Verdict>,
) -> Result<Roomy> {
    let mut tried = Tried::Nothing;
    'checks: loop {
        let verdict = judge()?;
        let full = (verdict.failure.as_deref())
            .is_some_and(|failure| disk::still_full(failure, world.free_space(), tried));
        if !full {
            return Ok(Roomy::Judged(verdict));
        }
        loop {
            let next = disk::next(tried);
            tried = disk::after(tried, next);
            match next {
                Next::Prune => {
                    progress("the sandbox's disk is full; removing what is safe to remove and running the checks again");
                    world.prune();
                    continue 'checks;
                }
                Next::Wait(time) => {
                    world.wait(time)?;
                    if disk::has_room(world.free_space()) {
                        progress("the sandbox's disk has room again; running the checks again");
                        continue 'checks;
                    }
                }
                Next::Park => {
                    let largest = world.disk().map(|disk| disk.largest);
                    return Ok(Roomy::Full(largest.unwrap_or_default()));
                }
            }
        }
    }
}

/// The checks in the sandbox in use, and GitHub through `gh`.
pub(super) struct Live;

impl World for Live {
    fn run_checks(&self, dir: &Path, checks: &[String]) -> Result<Option<Failed>> {
        run_checks(dir, checks)
    }

    fn renew_claim(&self, home: &Home, repo: &Path, number: u64) -> Result<()> {
        crate::jono::renew_claim(home, repo, number)
    }

    fn still_work(&self, home: &Home, repo: &Path, item: &WorkItem) -> Result<()> {
        match crate::jono::still_work(home, repo, item)? {
            Some(why) => Err(anyhow!(why)),
            None => Ok(()),
        }
    }

    fn land(&self, scene: &Scene, vcs: &dyn Vcs, change: &ToLand) -> Result<Landing> {
        let ok = crate::ahjo::untampered(scene.home, scene.repo)?;
        let forge = GhForge::new(scene.home, &ok);
        land(scene, &forge, vcs, change)
    }

    fn disk(&self) -> Option<Disk> {
        crate::sandbox::current().disk()
    }

    fn free_space(&self) -> Option<u64> {
        crate::sandbox::current().free_space()
    }

    fn prune(&self) {
        crate::sandbox::current().prune();
    }

    /// Sleeps a second at a time, so a stop request ends the wait.
    fn wait(&self, time: Duration) -> Result<()> {
        let started = std::time::Instant::now();
        while started.elapsed() < time {
            super::stop_point()?;
            std::thread::sleep(Duration::from_secs(1).min(time));
        }
        Ok(())
    }
}
