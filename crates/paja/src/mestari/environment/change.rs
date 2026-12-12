//! Making an item's environment change: the environment agent proposes it, [`super::edits`]
//! keeps it to the setup script and the CI toolchain version, and Paja, never an agent, commits it
//! from the default branch on a branch of its own and opens its pull request. One that touches
//! the safety boundary waits for the person's approval at its merge; any other lands at once once
//! CI passed. Either way the item is queued again, and its next run starts from the default
//! branch with the new toolchain. What can't be made goes to the arbiter, never the person.

use std::path::Path;

use anyhow::{anyhow, Context, Result};

use super::{
    branch, edits, held_question, prompt, question, schema, Proposal, MERGED, ROLE, SETUP,
    WORKFLOWS,
};
use crate::ahjo;
use crate::forge::{no_merge_method, Forge, GhForge, NewPullRequest, RepoSettings};
use crate::home::Home;
use crate::jono::{self, Status};
use crate::mestari::arbiter::{own_brief, settle};
use crate::mestari::boundary::EscalationReason;
use crate::mestari::decide::boundary_touched;
use crate::mestari::land::ci::{wait_for_ci, Ci};
use crate::mestari::land::{escalate_as, parked_line};
use crate::mestari::session::{Access, Answer, Request};
use crate::mestari::vcs::{fetch_tip, git, read_from_base};
use crate::mestari::{
    is_tampered, progress, record_step, stop_point, CiMode, Config, RunReport, Scene,
};
use crate::run::{EnvironmentHeld, Escalated};

/// What the checks need from the environment, as the builder said, and their last failure.
pub(in crate::mestari) struct Need<'a> {
    pub(in crate::mestari) need: &'a str,
    pub(in crate::mestari) failure: &'a str,
}

/// Make the environment change `need` asks for in round `round`, and land it or hold it for the
/// person; the arbiter settles what can't be made.
pub(in crate::mestari) fn change(
    scene: &Scene,
    config: &Config,
    round: u32,
    need: &Need,
) -> Result<RunReport> {
    let (home, repo, item, base) = (scene.home, scene.repo, scene.item, scene.base);
    let setup = read_from_base(repo, base, SETUP)?;
    let workflows = workflows_at(repo, base)?;
    progress("the environment agent is writing the environment change");
    let text = prompt(need.need, need.failure, setup.as_deref(), &workflows);
    record_step(scene, round, ROLE, None, None)?;
    let schema = schema();
    let request = Request::new(
        scene.env,
        base,
        scene.models,
        "builder",
        &text,
        Access::Read,
    )
    .schema(&schema);
    let proposal = match scene.agent.run(&request).and_then(Answer::finished) {
        Ok(out) => out.output::<Proposal>().and_then(Result::ok),
        // Tampering stops the run, and so does Ctrl-C; any other failure is the arbiter's.
        Err(err) if is_tampered(&err) => return Err(err),
        Err(_) => {
            stop_point()?;
            None
        }
    };
    let files = match proposal.map(|p| edits(&p, &workflows)) {
        Some(Ok(files)) => files,
        Some(Err(why)) => {
            return to_arbiter(scene, round, need, &format!("Paja refused it: {why}"))
        }
        None => return to_arbiter(scene, round, need, "the environment agent gave no change"),
    };
    let message = format!(
        "Environment: install what #{}'s checks need\n\n{}",
        item.number, need.need
    );
    let commit = commit_from(home, repo, base, &files, &message)?;
    let branch = branch(item.number);
    git(
        repo,
        &[
            "push",
            "--force",
            "origin",
            &format!("{commit}:refs/heads/{branch}"),
        ],
    )
    .with_context(|| format!("pushing the environment change to {branch}; check the network"))?;
    let ok = ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let pr = open(
        &forge,
        &branch,
        &config.target.branch,
        item.number,
        need.need,
    )?;
    let paths: Vec<String> = files.into_iter().map(|(path, _)| path).collect();
    let touched = boundary_touched(&paths, &config.boundary);
    if !touched.is_empty() {
        let held = EnvironmentHeld {
            pr,
            branch,
            commit,
            paths: touched,
        };
        return hold(scene, round, held);
    }
    match merge_opened(&forge, &item.repo, &pr, config)? {
        Merged::Merged => queued(scene, round, &pr),
        Merged::CiRed(checks) => to_arbiter(
            scene,
            round,
            need,
            &format!("CI failed on the environment change {pr}:\n{checks}"),
        ),
    }
}

/// Land the environment change the person approved at the safety boundary, while its branch is
/// still at the commit they approved, then queue the item again. A branch that moved is the
/// arbiter's to settle.
pub(in crate::mestari) fn land_approved(
    scene: &Scene,
    config: &Config,
    round: u32,
    held: &EnvironmentHeld,
) -> Result<RunReport> {
    let (home, repo, item) = (scene.home, scene.repo, scene.item);
    let tip = fetch_tip(repo, &held.branch).unwrap_or_default();
    if tip != held.commit {
        let need = Need {
            need: "the environment change the person approved",
            failure: "",
        };
        let why = format!(
            "the person approved {} at {}, but its branch {} moved since",
            held.pr, held.commit, held.branch
        );
        return to_arbiter(scene, round, &need, &why);
    }
    progress(&format!(
        "#{}: the person approved the environment change {}; merging it",
        item.number, held.pr
    ));
    let ok = ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let method = config
        .target
        .merge_method()
        .ok_or_else(|| anyhow!(no_merge_method(&item.repo)))?;
    forge
        .merge(&item.repo, &held.pr, method)
        .map_err(|unmerged| unmerged.error.context(format!("merging {}", held.pr)))?;
    // The approval is used: a later run of the item doesn't merge it again.
    record_step(scene, round, MERGED, None, None)?;
    queued(scene, round, &held.pr)
}

/// How the environment change's pull request ended.
#[derive(Debug, PartialEq, Eq)]
enum Merged {
    Merged,
    /// CI failed on it: the failed checks.
    CiRed(String),
}

/// Wait for `pr`'s CI as `config` says, then merge it on `forge`, in `repo` (`owner/name`).
fn merge_opened(forge: &dyn Forge, repo: &str, pr: &str, config: &Config) -> Result<Merged> {
    merge_when_green(forge, repo, pr, (config.ci, config.ci_wait), &config.target)
}

/// [`merge_opened`] with the CI mode and wait in minutes `ci`, and the repository's `target`.
fn merge_when_green(
    forge: &dyn Forge,
    repo: &str,
    pr: &str,
    ci: (CiMode, u64),
    target: &RepoSettings,
) -> Result<Merged> {
    if ci.0 == CiMode::Required {
        match wait_for_ci(forge, pr, ci.1, &|| false)? {
            Ci::Passed => {}
            Ci::Failed { checks, .. } => return Ok(Merged::CiRed(checks)),
            Ci::Conflicts(what) => return Ok(Merged::CiRed(what)),
        }
    }
    let method = target
        .merge_method()
        .ok_or_else(|| anyhow!(no_merge_method(repo)))?;
    forge
        .merge(repo, pr, method)
        .map_err(|unmerged| unmerged.error.context(format!("merging {pr}")))?;
    Ok(Merged::Merged)
}

/// The pull request of `branch` into `target`: the one open already, or a new one.
fn open(forge: &dyn Forge, branch: &str, target: &str, number: u64, need: &str) -> Result<String> {
    if let Some(pr) = forge.open_pull_request(branch)? {
        return Ok(pr);
    }
    let body = format!(
        "The checks of #{number} can't run because the environment installs the wrong \
         toolchain: they need {need}. Paja changed `.paja/setup` and the CI toolchain version, \
         and nothing else.\n\nRef #{number}"
    );
    forge.create_pull_request(&NewPullRequest {
        base: target,
        head: branch,
        title: &format!("Environment: the toolchain #{number} needs"),
        body: &body,
    })
}

/// The CI workflows on the default branch at `base`, each with its text.
fn workflows_at(repo: &Path, base: &str) -> Result<Vec<(String, String)>> {
    let listed = git(
        repo,
        &["ls-tree", "-r", "--name-only", base, "--", WORKFLOWS],
    )?;
    listed
        .lines()
        .filter(|path| path.ends_with(".yml") || path.ends_with(".yaml"))
        .map(|path| {
            Ok((
                path.to_string(),
                git(repo, &["show", &format!("{base}:{path}")])?,
            ))
        })
        .collect()
}

/// Commit `files` on `base` in a scratch worktree of `repo`, which is removed after; the commit.
fn commit_from(
    home: &Home,
    repo: &Path,
    base: &str,
    files: &[(String, String)],
    message: &str,
) -> Result<String> {
    let dir = home
        .envs_dir()
        .join(format!("environment-{}", std::process::id()));
    let shown = dir.to_string_lossy().into_owned();
    let _ = git(repo, &["worktree", "remove", "--force", &shown]);
    git(repo, &["worktree", "add", "--detach", &shown, base])?;
    let made = (|| {
        for (path, text) in files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, text)
                .with_context(|| format!("writing {}", target.display()))?;
        }
        let mut add = vec!["add", "--"];
        add.extend(files.iter().map(|(path, _)| path.as_str()));
        git(&dir, &add)?;
        git(&dir, &["commit", "-q", "-m", message])?;
        git(&dir, &["rev-parse", "HEAD"])
    })();
    let _ = git(repo, &["worktree", "remove", "--force", &shown]);
    made
}

/// Hold the environment change for the person at the safety boundary: they are asked only to
/// approve it.
fn hold(scene: &Scene, round: u32, held: EnvironmentHeld) -> Result<RunReport> {
    let (home, repo, item) = (scene.home, scene.repo, scene.item);
    let question = held_question(&held);
    let happened = format!(
        "The checks couldn't run because the environment installs the wrong toolchain; Paja \
         opened the environment change {}, which touches the safety boundary.",
        held.pr
    );
    let mut brief = own_brief(item, &question, &happened, round);
    brief.options = vec![super::APPROVE.to_string(), "reject".to_string()];
    let _ = ahjo::remove(home, &scene.env.name, true);
    let mut event = Escalated::new(&item.repo, item.number, round);
    event.environment = Some(held);
    let failed = escalate_as(home, repo, item, &question, Some(&brief), event)?;
    let what = format!(
        "#{}'s environment change waits for the person's approval",
        item.number
    );
    progress(&parked_line(&what, item.number, failed));
    Ok(RunReport::Escalated {
        number: item.number,
        question,
        rounds: round,
        reason: Some(EscalationReason::Environment),
    })
}

/// The environment change `pr` is on the default branch: the item is queued again, and its next
/// run starts from there with the new toolchain. The branch keeps the work; the worktree is freed.
fn queued(scene: &Scene, round: u32, pr: &str) -> Result<RunReport> {
    let (home, item) = (scene.home, scene.item);
    let _ = ahjo::remove(home, &scene.env.name, true);
    let note = format!("the environment change {pr} landed; the item goes on with it");
    jono::set_status(home, &item.repo, item.number, Status::Queued, Some(&note))?;
    progress(&format!("#{}: {note}", item.number));
    Ok(RunReport::Environment {
        number: item.number,
        pr: pr.to_string(),
        rounds: round,
    })
}

/// The arbiter settles an environment change that couldn't be made, and `why`.
fn to_arbiter(scene: &Scene, round: u32, need: &Need, why: &str) -> Result<RunReport> {
    progress(&format!("the environment change couldn't be made: {why}"));
    let asked = format!("{}\n\n{why}", question(need.need));
    settle(scene, &asked, "", need.failure, round)
}

#[cfg(test)]
mod tests {
    use super::{merge_when_green, Merged};
    use crate::forge::fake::{FakeForge, REPO};
    use crate::forge::{Checks, RepoSettings};
    use crate::mestari::CiMode;

    fn squash() -> RepoSettings {
        RepoSettings {
            branch: "main".into(),
            squash: true,
            merge_commit: false,
            rebase: false,
        }
    }

    /// The environment change's pull request on the in-memory forge, with CI ending as `ci`:
    /// how it ended, and whether the forge merged it.
    fn landed(ci: Checks) -> (Merged, bool) {
        let forge = FakeForge::default();
        let pr = forge.put_pull("paja/environment-5", "");
        forge.0.borrow_mut().checks = vec![ci];
        let required = (CiMode::Required, 1);
        let merged = merge_when_green(&forge, REPO, &pr, required, &squash()).unwrap();
        (merged, forge.pulls()[&pr].merged.is_some())
    }

    #[test]
    fn the_environment_change_lands_once_ci_passed_and_never_when_it_failed() {
        assert_eq!(landed(Checks::Passed), (Merged::Merged, true));
        let red = Checks::Failed {
            checks: "build\tfail".into(),
            log: None,
        };
        assert_eq!(landed(red), (Merged::CiRed("build\tfail".into()), false));
    }
}
