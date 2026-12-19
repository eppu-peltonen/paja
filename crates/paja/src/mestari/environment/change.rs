//! Making an item's environment change: the environment agent proposes it, [`super::edits`]
//! keeps it to the setup script and the CI toolchain version, and Paja, never an agent, commits it
//! from the default branch. Two independent reviewers read its diff before anything is pushed;
//! once both approve, it goes on a branch of its own and its pull request is opened. Once its CI
//! passed, one that touches the safety boundary waits for the person's approval at its merge, and
//! any other is merged. Either way the item is queued again, and its next run starts from the
//! default branch with the new toolchain. What can't be made, what a reviewer rejects and what CI
//! fails goes to the arbiter, never the person.

use std::path::Path;

use anyhow::{Context, Result};

use super::{
    branch, edits, held_question, prompt, review_prompt, reviewed, schema, Proposal, MERGED,
    REVIEWERS, ROLE, SETUP, WORKFLOWS,
};
use crate::ahjo;
use crate::forge::{no_merge_method, Forge, GhForge, NewPullRequest, RepoSettings};
use crate::home::Home;
use crate::jono::{self, Status};
use crate::mestari::arbiter::{own_brief, settle};
use crate::mestari::boundary::EscalationReason;
use leima::kaava::boundary_touched;

use crate::mestari::decide::environment_question;
use crate::mestari::land::ci::{stopped, wait_for_ci, Ci};
use crate::mestari::land::{escalate_as, parked_line};
use crate::mestari::review::review_schema;
use crate::mestari::session::{Access, Answer, Request};
use crate::mestari::vcs::{fetch_tip, git, read_from_base};
use crate::mestari::{
    is_tampered, progress, record_step, stop_point, CiMode, Config, Review, RunReport, Scene,
};
use crate::run::{EnvironmentHeld, Escalated};

/// What the checks need from the environment, as the builder said, and their last failure.
pub(in crate::mestari) struct Need<'a> {
    pub(in crate::mestari) need: &'a str,
    pub(in crate::mestari) failure: &'a str,
}

/// Make the environment change `need` asks for in round `round`, have it reviewed, and land it or
/// hold it for the person once CI passed; the arbiter settles what can't be made, what its
/// reviewers reject and what its CI fails.
pub(in crate::mestari) fn change(
    scene: &Scene,
    config: &Config,
    round: u32,
    need: &Need,
) -> Result<RunReport> {
    let (home, repo, item, base) = (scene.home, scene.repo, scene.item, scene.base);
    let workflows = workflows_at(repo, base)?;
    let files = match propose(scene, round, need, &workflows)? {
        Ok(files) => files,
        Err(why) => return to_arbiter(scene, round, need, &why),
    };
    let message = format!(
        "Environment: install what #{}'s checks need\n\n{}",
        item.number, need.need
    );
    let commit = commit_from(home, repo, base, &files, &message)?;
    // Nothing is pushed before its reviewers approve it.
    let diff = git(repo, &["diff", "--no-ext-diff", base, &commit])?;
    if let Err(why) = review(scene, round, need.need, &diff)? {
        return to_arbiter(scene, round, need, &why);
    }
    let branch = branch(item.number);
    let refspec = format!("{commit}:refs/heads/{branch}");
    git(repo, &["push", "--force", "origin", &refspec]).with_context(|| {
        format!("pushing the environment change to {branch}; check the network")
    })?;
    let ok = ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let target = &config.target.branch;
    let pr = open(&forge, &branch, target, item.number, need.need)?;
    let paths: Vec<String> = files.into_iter().map(|(path, _)| path).collect();
    // Reviewed and green before it is merged or held: red CI goes to the arbiter.
    if let CiEnd::Red(why) = ci_end(&forge, &pr, (config.ci, config.ci_wait))? {
        return to_arbiter(scene, round, need, &ci_red(&pr, &why));
    }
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
    match merge(&forge, &item.repo, &pr, &config.target) {
        Ok(()) => queued(scene, round, &pr),
        Err(why) => to_arbiter(scene, round, need, &why),
    }
}

/// The environment agent's change for `need`, kept to what [`super::edits`] allows given the
/// default branch's `workflows`: each file with its new text, or why there is none.
fn propose(
    scene: &Scene,
    round: u32,
    need: &Need,
    workflows: &[(String, String)],
) -> Result<std::result::Result<Vec<(String, String)>, String>> {
    let setup = read_from_base(scene.repo, scene.base, SETUP)?;
    progress("the environment agent is writing the environment change");
    let text = prompt(need.need, need.failure, setup.as_deref(), workflows);
    record_step(scene, round, ROLE, None, None)?;
    let schema = schema();
    let (env, base, models) = (scene.env, scene.base, scene.models);
    let request = Request::new(env, base, models, "builder", &text, Access::Read).schema(&schema);
    let Some(proposal) = answer::<Proposal>(scene, &request)? else {
        return Ok(Err("the environment agent gave no change".into()));
    };
    Ok(edits(&proposal, workflows).map_err(|why| format!("Paja refused it: {why}")))
}

/// What `request`'s agent answered, as a `T`: none when it gave nothing usable. Tampering and
/// Ctrl-C stop the run; any other failure is no answer.
fn answer<T: serde::de::DeserializeOwned>(scene: &Scene, request: &Request) -> Result<Option<T>> {
    match scene.agent.run(request).and_then(Answer::finished) {
        Ok(out) => Ok(out.output::<T>().and_then(Result::ok)),
        Err(err) if is_tampered(&err) => Err(err),
        Err(_) => {
            stop_point()?;
            Ok(None)
        }
    }
}

/// Have [`super::REVIEWERS`] independent reviewers read `diff`, the environment change made for
/// `need`: Ok when every one approved it ([`super::reviewed`]), else why not.
fn review(
    scene: &Scene,
    round: u32,
    need: &str,
    diff: &str,
) -> Result<std::result::Result<(), String>> {
    progress("two reviewers are reading the environment change");
    let text = review_prompt(need, diff);
    let schema = review_schema();
    let mut reviews = Vec::new();
    for seat in 1..=REVIEWERS {
        let role = if seat == 1 { "review" } else { "review-2" };
        record_step(scene, round, role, Some(seat), Some(REVIEWERS))?;
        let (env, base, models) = (scene.env, scene.base, scene.models);
        let request = Request::new(env, base, models, role, &text, Access::Read).schema(&schema);
        reviews.push(answer::<Review>(scene, &request)?);
    }
    Ok(reviewed(&reviews))
}

/// Land the environment change the person approved at the safety boundary, while its branch is
/// still at the commit they approved and once its CI passed, then queue the item again. A branch
/// that moved, CI that didn't pass and a merge the forge refused are the arbiter's to settle.
pub(in crate::mestari) fn land_approved(
    scene: &Scene,
    config: &Config,
    round: u32,
    held: &EnvironmentHeld,
) -> Result<RunReport> {
    let (home, repo, item) = (scene.home, scene.repo, scene.item);
    let need = Need {
        need: "the environment change the person approved",
        failure: "",
    };
    let tip = fetch_tip(repo, &held.branch).unwrap_or_default();
    if tip != held.commit {
        let why = format!(
            "the person approved {} at {}, but its branch {} moved since",
            held.pr, held.commit, held.branch
        );
        return to_arbiter(scene, round, &need, &why);
    }
    progress(&format!(
        "#{}: the person approved the environment change {}; merging it once CI passes",
        item.number, held.pr
    ));
    let ok = ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    if let CiEnd::Red(why) = ci_end(&forge, &held.pr, (config.ci, config.ci_wait))? {
        return to_arbiter(scene, round, &need, &ci_red(&held.pr, &why));
    }
    if let Err(why) = merge(&forge, &item.repo, &held.pr, &config.target) {
        return to_arbiter(scene, round, &need, &why);
    }
    // The approval is used: a later run of the item doesn't merge it again.
    record_step(scene, round, MERGED, None, None)?;
    queued(scene, round, &held.pr)
}

/// What the arbiter is told when CI didn't pass on the environment change `pr`, and `why`.
fn ci_red(pr: &str, why: &str) -> String {
    format!(
        "CI didn't pass on the environment change {pr}, so it was neither merged nor held:\n{why}"
    )
}

/// How CI ended on an environment change's pull request.
#[derive(Debug, PartialEq, Eq)]
enum CiEnd {
    /// Every check passed, or the repository has no CI (`.paja/ci` says `none`).
    Passed,
    /// It didn't pass: a check failed, the checks never reported in time, or the forge couldn't
    /// say. What happened, for the arbiter.
    Red(String),
}

/// Wait for `pr`'s CI as `ci` (the mode and the wait in minutes) says. Only Ctrl-C (`stop now`)
/// and tampering stop the run; every other way the wait ends short of green is [`CiEnd::Red`].
fn ci_end(forge: &dyn Forge, pr: &str, ci: (CiMode, u64)) -> Result<CiEnd> {
    if ci.0 == CiMode::None {
        return Ok(CiEnd::Passed);
    }
    match wait_for_ci(forge, pr, ci.1, &|| false) {
        Ok(Ci::Passed) => Ok(CiEnd::Passed),
        Ok(Ci::Failed { checks, .. }) => Ok(CiEnd::Red(checks)),
        Ok(Ci::Conflicts(what)) => Ok(CiEnd::Red(what)),
        Ok(Ci::Cancelled { checks }) => Ok(CiEnd::Red(format!(
            "CI was cancelled before it finished, and a cancelled check never counts as \
             passed:\n{checks}"
        ))),
        Err(err) if stopped(&err) || is_tampered(&err) => Err(err),
        Err(err) => Ok(CiEnd::Red(format!("{err:#}"))),
    }
}

/// Merge `pr` in `repo` (`owner/name`) as the repository's `target` allows; why not, for the
/// arbiter, when the forge refuses or no merge method is allowed.
fn merge(
    forge: &dyn Forge,
    repo: &str,
    pr: &str,
    target: &RepoSettings,
) -> std::result::Result<(), String> {
    let method = target.merge_method().ok_or_else(|| no_merge_method(repo))?;
    forge
        .merge(repo, pr, method)
        .map_err(|unmerged| format!("merging {pr} failed: {:#}", unmerged.error))
}

/// The pull request of `branch` into `target`: the one open already, or a new one.
fn open(forge: &dyn Forge, branch: &str, target: &str, number: u64, need: &str) -> Result<String> {
    // As landing does: a pull request the forge can't find is opened anew.
    if let Some(pr) = forge.open_pull_request(branch).ok().flatten() {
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
        let mut commit = identity(&dir);
        commit.extend(["commit", "-q", "-m", message]);
        git(&dir, &commit)?;
        git(&dir, &["rev-parse", "HEAD"])
    })();
    let _ = git(repo, &["worktree", "remove", "--force", &shown]);
    made
}

/// Who Paja's own environment commit in `dir` is by: the repository's git identity when it has
/// one, else Paja's, so a machine with none (a fresh CI runner) still makes it.
fn identity(dir: &Path) -> Vec<&'static str> {
    let set = |key| git(dir, &["config", key]).is_ok_and(|value| !value.is_empty());
    if set("user.name") && set("user.email") {
        return Vec::new();
    }
    vec!["-c", "user.name=Paja", "-c", "user.email=paja@localhost"]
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
    let _ = super::super::item_env::free(home, scene.env);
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
    let _ = super::super::item_env::free(home, scene.env);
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
    let asked = format!("{}\n\n{why}", environment_question(need.need));
    settle(scene, &asked, "", need.failure, round)
}

#[cfg(test)]
mod tests {
    use super::{ci_end, merge, CiEnd};
    use crate::forge::fake::{FakeForge, REPO};
    use crate::forge::{Checks, RepoSettings, Unmergeable};
    use crate::mestari::CiMode;

    fn squash() -> RepoSettings {
        RepoSettings {
            branch: "main".into(),
            squash: true,
            merge_commit: false,
            rebase: false,
        }
    }

    /// An environment change's pull request on the in-memory forge, its CI ending as `ci`.
    fn opened(ci: Checks) -> (FakeForge, String) {
        let forge = FakeForge::default();
        let pr = forge.put_pull("paja/environment-5", "");
        forge.0.borrow_mut().checks = vec![ci];
        (forge, pr)
    }

    #[test]
    fn green_ci_lets_the_change_on_and_red_ci_goes_to_the_arbiter() {
        let required = (CiMode::Required, 1);
        let (forge, pr) = opened(Checks::Passed);
        assert_eq!(ci_end(&forge, &pr, required).unwrap(), CiEnd::Passed);
        let red = Checks::Failed {
            checks: "build\tfail".into(),
            log: None,
        };
        let (forge, pr) = opened(red);
        assert_eq!(
            ci_end(&forge, &pr, required).unwrap(),
            CiEnd::Red("build\tfail".into())
        );
        // Without CI there is nothing to wait for.
        let (forge, pr) = opened(Checks::NoneYet);
        assert_eq!(
            ci_end(&forge, &pr, (CiMode::None, 1)).unwrap(),
            CiEnd::Passed
        );
    }

    #[test]
    fn checks_that_never_report_in_time_go_to_the_arbiter_not_an_error() {
        let (forge, pr) = opened(Checks::Running("check\tpending".into()));
        match ci_end(&forge, &pr, (CiMode::Required, 1)).unwrap() {
            CiEnd::Red(why) => assert!(why.contains("check\tpending"), "{why}"),
            CiEnd::Passed => panic!("CI still running is not green"),
        }
    }

    #[test]
    fn a_merge_lands_the_change_and_a_refused_one_goes_to_the_arbiter_not_an_error() {
        let (forge, pr) = opened(Checks::Passed);
        assert_eq!(merge(&forge, REPO, &pr, &squash()), Ok(()));
        assert!(forge.pulls()[&pr].merged.is_some());

        let (forge, pr) = opened(Checks::Passed);
        forge.0.borrow_mut().unmergeable = Some(Unmergeable::Conflict);
        let why = merge(&forge, REPO, &pr, &squash()).unwrap_err();
        assert!(why.contains(&format!("merging {pr} failed")), "{why}");
        assert!(forge.pulls()[&pr].merged.is_none());
    }
}
