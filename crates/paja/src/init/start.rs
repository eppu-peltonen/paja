//! Setting a repository up as the first step of its run: `paja run` (and Start in Paja Desk) on
//! a repository whose default branch has no checks (in `.leima/` or `.paja/`) opens Paja's setup pull request as
//! `paja init` does, or takes the one an earlier start left open, waits for its CI, merges it and
//! goes on to the run. Starting the run is the person's go-ahead for the setup.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

use super::pull_request::open_pull_request;
use super::{checks_paths, git, git_succeeds, Options, BRANCH, CHECKS_FILE};
use crate::ahjo;
use crate::forge::Forge;
use crate::home::Home;
use crate::mestari::{step_stopped, wait_for_ci, Ci, CiTimedOut};

/// The most minutes the setup waits for its pull request's CI.
const CI_MINUTES: u64 = 60;

/// The name of the default branch of the repository at `repo` when Paja isn't set up there: it
/// has the standard's checks in neither `.leima/` nor `.paja/`. None when Paja is set up, and when the branch can't be read here (no
/// checkout, no `origin`, no default branch), which the run itself then reports. The branch is
/// read as the run reads it ([`ahjo::default_branch`]); only a repository that lacks the file
/// is fetched to make sure, so a set-up repository's run fetches as it always has.
fn not_set_up(home: &Home, repo: &Path) -> Result<Option<String>> {
    let Ok(ok) = ahjo::untampered(home, repo) else {
        return Ok(None);
    };
    if !git_succeeds(ok.path(), &["remote", "get-url", "origin"]) {
        return Ok(None);
    }
    let lacks = || {
        let (commit, rev) = ahjo::default_branch(&ok).ok().flatten()?;
        for path in checks_paths() {
            if ahjo::show_at(ok.path(), &commit, &path).ok()?.is_some() {
                return None;
            }
        }
        // `origin/HEAD` stands for the branch it points at, which GitHub is asked by name.
        let rev = if rev == "origin/HEAD" {
            git(
                ok.path(),
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
            )
            .ok()?
        } else {
            rev
        };
        Some(rev.strip_prefix("origin/").unwrap_or(&rev).to_string())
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
/// merges a pull request; a run nobody confirms sets up only where its agents may run
/// ([`may_set_up`]).
pub fn before_run(home: &Home, repo: &Path, confirm: bool, skip: bool) -> Result<()> {
    if skip {
        return Ok(());
    }
    let done = set_up_if_needed(home, repo, confirm);
    // Nobody watches a run nobody confirmed (Desk's Start, a loop, a pool): Posti tells, as it
    // does when such a run stops, unless the person stopped it or it was started wrongly.
    if let Err(err) = &done {
        let fatal = crate::mestari::is_fatal(err);
        let mistake = crate::mestari::is_mistake(err) && !fatal;
        let stopped = crate::platform::interrupts() > 0 || step_stopped(err);
        if !confirm && !mistake && !stopped {
            crate::posti::stopped(home, repo);
        }
    }
    done
}

/// [`before_run`]'s work: ask, check the run may start agents, and set up.
fn set_up_if_needed(home: &Home, repo: &Path, confirm: bool) -> Result<()> {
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
    may_set_up(home, confirm)?;
    set_up(home, repo, &branch)
}

/// Whether a run that sets its repository up first may start the init agent: where the
/// sandbox in use puts it, by the rule every run follows ([`crate::mestari::may_run_here`];
/// `confirmed` is whether the person answers for it), and not while a usage window is used up,
/// as a run starts nothing then.
fn may_set_up(home: &Home, confirmed: bool) -> Result<()> {
    let backend = crate::sandbox::choose()?;
    crate::mestari::may_run_here(home, confirmed, backend.why)?;
    let events = home.events().read_all()?;
    let now = crate::events::now_ms();
    if let Some((resets_at, why)) = crate::mestari::usage_pause_why(&events, now) {
        bail!(
            "Paja doesn't set this repository up until a usage window resets ({why}); start \
             again at {} (`paja factory check-usage` checks the window now)",
            crate::mestari::format_utc(resets_at)
        );
    }
    Ok(())
}

/// Ask on stderr whether to set up the repository, whose default branch is `branch`, as a run
/// asks before its first agent (`PAJA_TEST_ANSWER` answers in debug builds).
fn confirmed(branch: &str) -> Result<bool> {
    crate::mestari::progress(&format!(
        "Paja isn't set up for this repository yet ({CHECKS_FILE} isn't on {branch}). Setting it \
         up opens Paja's setup pull request, as `paja init` does, and merges it once its CI passes."
    ));
    crate::mestari::confirmed()
}

/// Set the repository at `repo` up for Paja on its default branch `branch`, which has no
/// checks: open the setup pull request (or take the open one), wait for its CI and merge
/// it. Each stage writes a progress line on stderr.
fn set_up(home: &Home, repo: &Path, branch: &str) -> Result<()> {
    let progress = crate::mestari::progress;
    progress(&format!(
        "init: Paja isn't set up for this repository yet ({CHECKS_FILE} isn't on {branch}); \
         setting it up first"
    ));
    let ok = ahjo::untampered(home, repo)?;
    let top = PathBuf::from(git(ok.path(), &["rev-parse", "--show-toplevel"])?);
    let local = checks_paths().into_iter().find(|path| {
        git_succeeds(
            &top,
            &["cat-file", "-e", &format!("refs/heads/{branch}:{path}")],
        )
    });
    if let Some(path) = local {
        bail!(
            "{path} is on your local {branch} in {} but not on origin's; push {branch}, then \
             start again",
            top.display()
        );
    }
    let pull_request = match open_pull_request(home, &ok, Some(branch))? {
        Some(url) => {
            progress(&format!(
                "init: taking up the setup pull request already open, {url}"
            ));
            url
        }
        None => {
            // `paja init` opens its pull request into the branch origin/HEAD names, which can
            // lag behind a renamed default branch on GitHub: the setup is judged against `branch`.
            let (base, _) = super::default_branch(&top)?;
            if base != branch {
                bail!(
                    "`paja init` would open the setup pull request into {base} (the branch this \
                     checkout's origin/HEAD names, or main or master when it names none), but \
                     the repository's default branch is {branch}; run `git remote set-head \
                     origin --auto` in {}, then start again",
                    top.display()
                );
            }
            stopped_before(&top)?;
            let report = super::run(home, repo, Options::default())?;
            progress(&format!(
                "init: opened the setup pull request {}",
                report.pull_request
            ));
            report.pull_request
        }
    };
    stopped_before(&top)?;
    let head = setup_head(&top, branch, &pull_request)?;
    // A gate with no command would pass every change: the person fills it in first.
    let checks = ahjo::show_at(&top, &head, CHECKS_FILE)?.unwrap_or_default();
    if crate::mestari::lines(&checks).is_empty() {
        bail!(
            "Paja's setup pull request {pull_request} is open, but its {CHECKS_FILE} has no \
             commands (Paja found no checks it knows for this repository): put the check \
             commands there on {BRANCH} in this checkout (`git switch {BRANCH}`, commit, `git \
             push origin {BRANCH}`), then press Start in Paja Desk (or run `paja run`) again, \
             or merge {pull_request} by hand"
        );
    }
    // Nobody reviews this pull request, so the person sees what it lets agents run.
    let commands = ahjo::show_at(&top, &head, super::COMMANDS_FILE)?.unwrap_or_default();
    progress(&format!(
        "init: {pull_request} sets the checks to {} and lets agents run {}",
        crate::mestari::lines(&checks).join("; "),
        or_none(&crate::mestari::lines(&commands).join(", "))
    ));
    let forge = ok.forge(home);
    let head_ci = ahjo::show_at(&top, &head, crate::mestari::CI_FILE)?.unwrap_or_default();
    let ci_none = matches!(
        crate::mestari::parse_ci(&head_ci),
        Ok((crate::mestari::CiMode::None, _))
    );
    let wait = forge.has_workflow()? || !ci_none;
    land(&forge, &pull_request, &head, wait)?;
    git(&top, &["fetch", "-q", "origin", branch])?;
    progress(&format!(
        "init: merged {pull_request}; Paja is set up, and the run goes on"
    ));
    Ok(())
}

/// `text`, or "nothing more" when it is empty.
fn or_none(text: &str) -> &str {
    if text.is_empty() {
        "nothing more"
    } else {
        text
    }
}

/// Stop the setup when the person has asked the run to stop (a first `stop now` lets the step
/// under way finish), before it writes anything to GitHub at `top`.
fn stopped_before(top: &Path) -> Result<()> {
    if crate::platform::interrupts() > 0 {
        bail!(
            "stopped before Paja's setup went on; press Start in Paja Desk (or run `paja run`) \
             in {} again to set the repository up",
            top.display()
        );
    }
    Ok(())
}

/// The files Paja's setup writes: what a setup pull request may change and still be merged
/// with no reviewer.
fn written_by_setup(path: &str) -> bool {
    path.starts_with(".paja/") || path == super::CLAUDE_FILE || path == super::WORKFLOW_FILE
}

/// The commit at the head of `paja/init` on `origin`, fetched, once it is known to be the one
/// this checkout's setup pushed (its local `paja/init`) and to change only what the setup
/// writes: a pull request from it that someone else pushed to is theirs to review.
fn setup_head(top: &Path, branch: &str, pr: &str) -> Result<String> {
    let tracking = format!("refs/remotes/origin/{BRANCH}");
    git(
        top,
        &[
            "fetch",
            "-q",
            "origin",
            &format!("+refs/heads/{BRANCH}:{tracking}"),
        ],
    )?;
    let head = git(
        top,
        &["rev-parse", "--verify", &format!("{tracking}^{{commit}}")],
    )?;
    let review = "so Paja won't merge it unreviewed; review and merge it by hand, or close it \
                  and start again";
    let pushed = git(
        top,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{BRANCH}"),
        ],
    );
    if pushed.as_deref().ok() != Some(head.as_str()) {
        bail!(
            "Paja's setup pull request {pr} is at {head}, which this checkout's setup didn't \
             push (it has {}), {review}",
            pushed.as_deref().unwrap_or("no local paja/init")
        );
    }
    // Every path a rename touches, both its ends: a rename would otherwise show only where the
    // file went.
    let changed = git(
        top,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &format!("refs/remotes/origin/{branch}...{head}"),
        ],
    )?;
    let foreign: Vec<&str> = changed
        .split('\0')
        .map(str::trim)
        .filter(|path| !path.is_empty() && !written_by_setup(path))
        .collect();
    if !foreign.is_empty() {
        bail!(
            "Paja's setup pull request {pr} also changes {}, which Paja's setup never writes, \
             {review}",
            foreign.join(", ")
        );
    }
    Ok(head)
}

/// Wait for the setup pull request `pr`'s CI, when `wait` (the repository or the pull request
/// has workflows), as a run waits for a change's ([`wait_for_ci`]), and merge it while its head
/// is still `head`, the commit judged.
fn land(forge: &dyn Forge, pr: &str, head: &str, wait: bool) -> Result<()> {
    let again = format!(
        "press Start in Paja Desk (or run `paja run`) again, which takes this pull request up \
         where it is, or merge {pr} by hand"
    );
    let stop = || -> Result<()> {
        if crate::platform::interrupts() > 0 {
            bail!("stopped before merging Paja's setup pull request {pr}; to go on, {again}");
        }
        Ok(())
    };
    if wait {
        stop()?;
        crate::mestari::progress(&format!("init: waiting for the CI of {pr}"));
        match wait_for_ci(forge, pr, CI_MINUTES, &|| false) {
            Ok(Ci::Passed) => {}
            Ok(Ci::Failed { checks, log }) => {
                let log = log.map(|log| format!("\n{log}")).unwrap_or_default();
                bail!(
                    "Paja's setup pull request {pr} is open, but its CI failed:\n{checks}{log}\n\
                     Fix it on {BRANCH} in this checkout, changing only `.paja/`, `CLAUDE.md` \
                     or the workflow it adds (`git switch {BRANCH}`, commit, `git push origin \
                     {BRANCH}`), then {again}; a fix that needs more is the pull request's to \
                     review: merge it by hand"
                );
            }
            Ok(Ci::Cancelled { checks }) => bail!(
                "Paja's setup pull request {pr} is open, but Paja didn't merge it: these CI \
                 checks were cancelled, and a cancelled check never counts as passed:\n{checks}\n\
                 Re-run them on GitHub (or push to {BRANCH} again), then {again}"
            ),
            Ok(Ci::Conflicts(text)) => bail!(
                "Paja's setup pull request {pr} is open, but its CI didn't run: {text}; then {again}"
            ),
            Err(err) if err.is::<CiTimedOut>() => bail!(
                "Paja's setup pull request {pr} is open, but Paja didn't merge it: no CI check \
                 started on it, or one was still going, within the wait. Look at its checks on \
                 GitHub (the workflows must run on pull requests), then {again}"
            ),
            Err(err) => {
                return Err(err.context(format!(
                    "waiting for the CI of Paja's setup pull request {pr}; to go on, {again}"
                )))
            }
        }
    }
    stop()?;
    let name = forge.repo_name()?;
    let method = forge.settings()?.merge_method().ok_or_else(|| {
        anyhow!(
            "Paja's setup pull request {pr} is open, but {name} allows no merge method: under \
             Settings > General > Pull Requests, allow squash merging, then {again}"
        )
    })?;
    forge.merge_at(&name, pr, method, head).map_err(|unmerged| {
        let advice = unmerged
            .advice
            .map(|advice| format!(" ({advice})"))
            .unwrap_or_default();
        unmerged.error.context(format!(
            "Paja's setup pull request {pr} is open, but it didn't merge{advice} (it may have \
             changed since its CI ran); fix that, then {again}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::fake::FakeForge;
    use crate::forge::{Checks, MergeMethod, RepoSettings, Unmergeable};

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    fn forge(checks: Vec<Checks>) -> (FakeForge, String) {
        let forge = FakeForge::default();
        let pr = forge.put_pull(BRANCH, "Sets this repository up for Paja");
        forge.0.borrow_mut().checks = checks;
        (forge, pr)
    }

    fn merged(forge: &FakeForge, pr: &str) -> Option<MergeMethod> {
        forge.pulls()[pr].merged
    }

    #[test]
    fn with_no_ci_to_wait_for_the_setup_merges_at_once_at_the_commit_judged() {
        let (forge, pr) = forge(vec![Checks::Failed {
            checks: "never asked".into(),
            log: None,
        }]);
        land(&forge, &pr, HEAD, false).unwrap();
        assert_eq!(merged(&forge, &pr), Some(MergeMethod::Squash));
        assert_eq!(forge.0.borrow().watched, 0);
        assert_eq!(forge.0.borrow().merged_at.as_deref(), Some(HEAD));
    }

    #[test]
    fn the_setup_merges_once_its_ci_passes() {
        let (forge, pr) = forge(vec![Checks::Passed]);
        land(&forge, &pr, HEAD, true).unwrap();
        assert_eq!(merged(&forge, &pr), Some(MergeMethod::Squash));
        assert_eq!(forge.0.borrow().merged_at.as_deref(), Some(HEAD));
    }

    #[test]
    fn failed_ci_leaves_the_setup_open_and_says_what_to_do() {
        let failed = Checks::Failed {
            checks: "test\tfail\thttps://example.com/run/1".into(),
            log: Some("error: no tests".into()),
        };
        let (forge, pr) = forge(vec![failed]);
        let err = format!("{:#}", land(&forge, &pr, HEAD, true).unwrap_err());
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
    fn ci_still_going_at_the_limit_stops_the_setup_unmerged() {
        let (forge, pr) = forge(vec![Checks::Running("test\tpending".into())]);
        let err = format!("{:#}", land(&forge, &pr, HEAD, true).unwrap_err());
        assert!(
            err.contains("Paja didn't merge it") && err.contains("Start"),
            "{err}"
        );
        assert_eq!(merged(&forge, &pr), None);
    }

    #[test]
    fn a_refused_merge_or_no_merge_method_says_how_to_go_on() {
        let (forge, pr) = forge(Vec::new());
        forge.0.borrow_mut().unmergeable = Some(Unmergeable::Conflict);
        let err = format!("{:#}", land(&forge, &pr, HEAD, false).unwrap_err());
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
        let err = format!("{:#}", land(&forge, &pr, HEAD, false).unwrap_err());
        assert!(err.contains("allows no merge method"), "{err}");
        assert_eq!(merged(&forge, &pr), None);
    }

    #[test]
    fn only_what_the_setup_writes_may_be_merged_unreviewed() {
        for path in [
            ".paja/checks",
            ".paja/commands",
            "CLAUDE.md",
            ".github/workflows/paja.yml",
        ] {
            assert!(written_by_setup(path), "{path}");
        }
        for path in [
            "src/main.rs",
            ".github/workflows/ci.yml",
            "build.rs",
            "paja/checks",
        ] {
            assert!(!written_by_setup(path), "{path}");
        }
    }
}
