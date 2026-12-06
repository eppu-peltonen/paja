//! Setting a repository up as the first step of its run: `paja run` (and Start in Paja Desk) on
//! a repository whose default branch has no `.paja/checks` opens Paja's setup pull request as
//! `paja init` does, or takes the one an earlier start left open, waits for its CI, merges it and
//! goes on to the run. Starting the run is the person's go-ahead for the setup.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::Serialize;

use super::pull_request::open_pull_request;
use super::{git, git_succeeds, Options, BRANCH, CHECKS_FILE};
use crate::ahjo;
use crate::forge::{Checks, Forge, GhForge};
use crate::home::Home;

/// What setting the repository up did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetUp {
    /// The setup pull request, now merged.
    pub pull_request: String,
    /// This start opened it; false when an earlier start or `paja init` had.
    pub opened: bool,
    /// The check commands it put in `.paja/checks`; empty when an earlier one was taken.
    pub checks: Vec<String>,
}

/// How long the setup waits for its pull request's CI.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wait {
    /// No check at all by then means the repository's workflows don't run on pull requests.
    pub(super) appear: Duration,
    /// CI still going by then stops the setup.
    pub(super) limit: Duration,
    /// How long to wait before looking again while no check has started.
    pub(super) again: Duration,
}

const WAIT: Wait = Wait {
    appear: Duration::from_secs(10 * 60),
    limit: Duration::from_secs(60 * 60),
    again: Duration::from_secs(10),
};

/// The name of the default branch of the repository at `repo` when Paja isn't set up there: it
/// has no `.paja/checks`. None when Paja is set up, and when the branch can't be read here (no
/// checkout, no `origin`, no default branch), which the run itself then reports. The branch is
/// read as the run reads it ([`ahjo::default_branch`]); only a repository that lacks the file
/// is fetched to make sure, so a set-up repository's run fetches as it always has.
pub fn not_set_up(home: &Home, repo: &Path) -> Result<Option<String>> {
    let Ok(ok) = ahjo::untampered(home, repo) else {
        return Ok(None);
    };
    if !git_succeeds(ok.path(), &["remote", "get-url", "origin"]) {
        return Ok(None);
    }
    let lacks = || {
        let (commit, rev) = ahjo::default_branch(&ok).ok().flatten()?;
        let file = ahjo::show_at(ok.path(), &commit, CHECKS_FILE).ok()?;
        file.is_none()
            .then(|| rev.strip_prefix("origin/").unwrap_or(&rev).to_string())
    };
    if lacks().is_none() {
        return Ok(None);
    }
    git(ok.path(), &["fetch", "-q", "origin"]).map_err(|err| {
        err.context(
            "fetching origin to see whether Paja is set up; check the network and `gh auth status`",
        )
    })?;
    Ok(lacks())
}

/// What `paja run` does before its pass or its pool: set the repository up when Paja isn't set
/// up for it ([`set_up`]). Not for a pool's worker, whose pool did it, nor a run after a tamper
/// stop, which records the person's check before running git there again (`skip`). On a
/// terminal (`confirm`) the person is asked first, since the setup runs the init agent and
/// merges a pull request (`PAJA_TEST_ANSWER` answers in debug builds); a run nobody confirms
/// sets up only where its agents may run ([`crate::mestari::ready::may_set_up`]).
pub fn before_run(home: &Home, repo: &Path, confirm: bool, skip: bool) -> Result<()> {
    if skip {
        return Ok(());
    }
    let Some(branch) = not_set_up(home, repo)? else {
        return Ok(());
    };
    if confirm && !confirmed(&branch)? {
        bail!(
            "Paja isn't set up for this repository yet, and the setup was declined; run `paja \
             init` to open the setup pull request without merging it, or `paja run` again and \
             answer yes"
        );
    }
    crate::mestari::ready::may_set_up(home, confirm)?;
    set_up(home, repo)?;
    Ok(())
}

/// Ask on stderr whether to set up the repository, whose default branch is `branch`.
fn confirmed(branch: &str) -> Result<bool> {
    crate::mestari::progress(&format!(
        "Paja isn't set up for this repository yet ({CHECKS_FILE} isn't on {branch}). Setting it \
         up opens Paja's setup pull request, as `paja init` does, and merges it once its CI passes."
    ));
    eprint!("Set it up now? [y/N] ");
    let mut answer = String::new();
    match std::env::var("PAJA_TEST_ANSWER") {
        Ok(forced) if cfg!(debug_assertions) => answer = forced,
        _ => {
            std::io::stdin().read_line(&mut answer)?;
        }
    }
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Set the repository at `repo` up for Paja when its default branch isn't: open the setup pull
/// request (or take the open one), wait for its CI and merge it. None when Paja was set up
/// already. Each stage writes a progress line on stderr.
pub fn set_up(home: &Home, repo: &Path) -> Result<Option<SetUp>> {
    let Some(branch) = not_set_up(home, repo)? else {
        return Ok(None);
    };
    let progress = crate::mestari::progress;
    progress(&format!(
        "init: Paja isn't set up for this repository yet ({CHECKS_FILE} isn't on {branch}); \
         setting it up first"
    ));
    let ok = ahjo::untampered(home, repo)?;
    let (pull_request, opened, checks) = match open_pull_request(&ok)? {
        Some(url) => {
            progress(&format!(
                "init: taking the setup pull request already open, {url}"
            ));
            (url, false, Vec::new())
        }
        None => {
            let report = super::run(home, repo, Options::default())?;
            progress(&format!(
                "init: opened the setup pull request {}",
                report.pull_request
            ));
            let checks = report
                .detected
                .checks
                .into_iter()
                .map(|c| c.command)
                .collect();
            (report.pull_request, true, checks)
        }
    };
    let forge = GhForge::new(home, &ok);
    land(&forge, &pull_request, &branch, WAIT, &std::thread::sleep)?;
    let top = PathBuf::from(git(ok.path(), &["rev-parse", "--show-toplevel"])?);
    git(&top, &["fetch", "-q", "origin", &branch])?;
    progress(&format!(
        "init: merged {pull_request}; Paja is set up, and the run goes on"
    ));
    Ok(Some(SetUp {
        pull_request,
        opened,
        checks,
    }))
}

/// Wait for the setup pull request `pr`'s CI and merge it into `branch`. A repository with no
/// workflows has nothing to wait for; one whose workflows start no check on the pull request
/// within `wait.appear` doesn't run them on pull requests.
pub(super) fn land(
    forge: &dyn Forge,
    pr: &str,
    branch: &str,
    wait: Wait,
    sleep: &dyn Fn(Duration),
) -> Result<()> {
    let again = format!(
        "press Start in Paja Desk (or run `paja run`) again, which takes this pull request up \
         where it is, or merge {pr} by hand"
    );
    if forge.has_workflow()? {
        crate::mestari::progress(&format!("init: waiting for the CI of {pr}"));
        let start = Instant::now();
        let deadline = start + wait.limit;
        loop {
            match forge.watch_checks(pr, deadline)? {
                Checks::Passed => break,
                Checks::NoneYet if start.elapsed() >= wait.appear => break,
                Checks::NoneYet if crate::platform::interrupts() > 0 => bail!(
                    "stopped while waiting for the CI of Paja's setup pull request {pr}; to go on, {again}"
                ),
                Checks::NoneYet => sleep(wait.again),
                Checks::Failed { checks, log } => {
                    let log = log.map(|log| format!("\n{log}")).unwrap_or_default();
                    bail!(
                        "Paja's setup pull request {pr} is open, but its CI failed:\n{checks}{log}\n\
                         Fix what failed on its branch {BRANCH} (or on {branch}, if it fails \
                         there too), then {again}"
                    );
                }
                Checks::Running(table) => bail!(
                    "Paja's setup pull request {pr} is open, but its CI was still going after \
                     {} minutes:\n{table}\nWait for it to finish, then {again}",
                    wait.limit.as_secs() / 60
                ),
            }
        }
    }
    let name = forge.repo_name()?;
    let method = forge.settings()?.merge_method().ok_or_else(|| {
        anyhow!(
            "Paja's setup pull request {pr} is open, but {name} allows no merge method: under \
             Settings > General > Pull Requests, allow squash merging, then {again}"
        )
    })?;
    forge.merge(&name, pr, method).map_err(|unmerged| {
        let advice = unmerged
            .advice
            .map(|advice| format!(" ({advice})"))
            .unwrap_or_default();
        unmerged.error.context(format!(
            "Paja's setup pull request {pr} is open, but it didn't merge{advice}; fix that, then {again}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::fake::FakeForge;
    use crate::forge::{MergeMethod, RepoSettings, Unmergeable};

    const NOW: Wait = Wait {
        appear: Duration::ZERO,
        limit: Duration::from_secs(60),
        again: Duration::ZERO,
    };

    fn forge(workflow: bool, checks: Vec<Checks>) -> (FakeForge, String) {
        let forge = FakeForge::default();
        let pr = forge.put_pull(BRANCH, "Sets this repository up for Paja");
        forge.0.borrow_mut().workflow = workflow;
        forge.0.borrow_mut().checks = checks;
        (forge, pr)
    }

    fn merged(forge: &FakeForge, pr: &str) -> Option<MergeMethod> {
        forge.pulls()[pr].merged
    }

    #[test]
    fn a_repository_without_workflows_merges_the_setup_at_once() {
        let (forge, pr) = forge(false, Vec::new());
        land(&forge, &pr, "main", WAIT, &|_| panic!("no wait")).unwrap();
        assert_eq!(merged(&forge, &pr), Some(MergeMethod::Squash));
        assert_eq!(forge.0.borrow().watched, 0);
    }

    #[test]
    fn the_setup_merges_once_its_ci_passes() {
        let (forge, pr) = forge(true, vec![Checks::NoneYet, Checks::Passed]);
        let waits = std::cell::Cell::new(0);
        let wait = Wait {
            appear: Duration::from_secs(600),
            ..NOW
        };
        land(&forge, &pr, "main", wait, &|_| waits.set(waits.get() + 1)).unwrap();
        assert_eq!(merged(&forge, &pr), Some(MergeMethod::Squash));
        assert_eq!(waits.get(), 1);
    }

    #[test]
    fn workflows_that_start_no_check_on_the_pull_request_dont_hold_the_setup() {
        let (forge, pr) = forge(true, vec![Checks::NoneYet]);
        land(&forge, &pr, "main", NOW, &|_| {}).unwrap();
        assert_eq!(merged(&forge, &pr), Some(MergeMethod::Squash));
    }

    #[test]
    fn failed_ci_leaves_the_setup_open_and_says_what_to_do() {
        let failed = Checks::Failed {
            checks: "test\tfail\thttps://example.com/run/1".into(),
            log: Some("error: no tests".into()),
        };
        let (forge, pr) = forge(true, vec![failed]);
        let err = format!("{:#}", land(&forge, &pr, "main", NOW, &|_| {}).unwrap_err());
        assert_eq!(merged(&forge, &pr), None);
        for part in [
            "CI failed",
            "test\tfail",
            "error: no tests",
            "paja/init",
            "Start",
            "by hand",
        ] {
            assert!(err.contains(part), "{part}: {err}");
        }
    }

    #[test]
    fn ci_still_going_at_the_limit_stops_the_setup() {
        let (forge, pr) = forge(true, vec![Checks::Running("test\tpending".into())]);
        let err = format!("{:#}", land(&forge, &pr, "main", NOW, &|_| {}).unwrap_err());
        assert!(err.contains("still going after 1 minutes"), "{err}");
        assert_eq!(merged(&forge, &pr), None);
    }

    #[test]
    fn a_refused_merge_or_no_merge_method_says_how_to_go_on() {
        let (forge, pr) = forge(false, Vec::new());
        forge.0.borrow_mut().unmergeable = Some(Unmergeable::Conflict);
        let err = format!("{:#}", land(&forge, &pr, "main", NOW, &|_| {}).unwrap_err());
        assert!(
            err.contains("didn't merge") && err.contains("Start"),
            "{err}"
        );

        forge.0.borrow_mut().settings = Some(RepoSettings {
            branch: "main".into(),
            squash: false,
            merge_commit: false,
            rebase: false,
        });
        let err = format!("{:#}", land(&forge, &pr, "main", NOW, &|_| {}).unwrap_err());
        assert!(err.contains("allows no merge method"), "{err}");
        assert_eq!(merged(&forge, &pr), None);
    }
}
