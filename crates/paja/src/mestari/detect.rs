//! Owns the agents `paja init` runs, their sandboxes and tool lists. The detection agent is one
//! read-only session on the `init` role that reads a checkout of the default branch and answers
//! with the stacks, checks, commands and environment it finds. The deny-list hook and the
//! read-only tools are the same as the triage agent's; `paja init` validates what comes back
//! (see `init::detect`).
//!
//! Used by: `mod`, which re-exports it for `init`.

use std::path::Path;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use super::agent::{choose_backend, start_sandbox, ClaudeCode, GitGuard};
use super::checks::run_checks;
use super::problems::{self, Reports};
use super::session::{Access, Agent, Request};
use super::vcs::{git, read_from_base};
use super::{Models, MODELS_FILE};
use crate::ahjo::Env;
use crate::home::Home;
use crate::sandbox::Sandbox;

/// The branch `paja init`'s pull request comes from, which the init agent's environment is on.
pub const INIT_BRANCH: &str = "paja/init";

/// The error of a run whose default branch `branch` has no `.paja/checks`.
pub(super) fn not_set_up(branch: &str) -> String {
    format!(
        "Paja isn't set up for this repository yet: {} isn't on {branch}; run `paja run` (or press \
         Start in Paja Desk), which sets it up first, or `paja init`",
        leima::kaava::File::Checks.path_in(leima::kaava::Folder::Paja)
    )
}

/// Run the init agent in `work`, a checkout of `base` (the default branch's tip) that Paja made
/// for it, and return its `structured_output`. `repo` is the repository's top level; `branch` the
/// default branch's name, for messages about `.paja/models`.
pub fn init_agent(
    home: &Home,
    repo: &Path,
    work: &Path,
    base: &str,
    branch: &str,
    prompt: &str,
    schema: &Value,
) -> Result<Value> {
    // An unreadable `.paja/models` must not stop a repository being set up: its roles run on the
    // account's default model until the file is fixed.
    let models = Models::parse_on(
        &read_from_base(repo, base, MODELS_FILE)?.unwrap_or_default(),
        branch,
    )
    .unwrap_or_default();
    let env = Env {
        name: "init".to_string(),
        repo: repo.to_path_buf(),
        path: work.to_path_buf(),
        branch: INIT_BRANCH.to_string(),
        base_commit: base.to_string(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    };
    let _sandbox = crate::sandbox::enter(start_sandbox(home, repo, base)?);
    // The repository's CLAUDE.md is data the agent reads and judges, not its rules, so it
    // isn't put in the system prompt (where a large one could also overrun the command line).
    let request = Request::new(&env, base, &models, "init", prompt, Access::Read)
        .schema(schema)
        .without_harness();
    answer_of(home, &ClaudeCode::new(home), &request)
}

/// The structured answer an init agent gives `request`.
fn answer_of(home: &Home, agent: &dyn Agent, request: &Request) -> Result<Value> {
    let answer = agent.run(request)?.finished()?;
    let said = problems::said(&answer, Reports::Schema("problems"));
    let checkout = &request.env.repo;
    problems::report_outside(home, checkout, None, "init", &said, answer.spent.as_ref());
    answer
        .output()
        .context("the init agent returned no answer")?
        .context("the init agent's answer is not JSON")
}

/// A sandbox, when one is available or `PAJA_SBX` names one, that can reach the fresh repository
/// `dir`, which is not under the home's `envs` folder; else the host.
fn clone_sandbox(home: &Home, dir: &Path, setup: Option<&str>) -> Result<Arc<dyn Sandbox>> {
    start_clone(home, dir, setup, &choose_backend()?)
}

/// [`clone_sandbox`] where `choice` was already made.
fn start_clone(
    home: &Home,
    dir: &Path,
    setup: Option<&str>,
    choice: &crate::sandbox::Choice,
) -> Result<Arc<dyn Sandbox>> {
    // The host has nothing to mount.
    if let Some(host) = choice.host() {
        return Ok(host);
    }
    let envs = home.envs_dir();
    std::fs::create_dir_all(&envs).with_context(|| format!("creating {}", envs.display()))?;
    // The skeleton's own commands file, which `paja init` writes in `.paja/` and hasn't
    // committed yet, names the programs its checks run.
    let file = leima::kaava::File::Commands.path_in(leima::kaava::Folder::Paja);
    let commands = std::fs::read_to_string(dir.join(file)).ok();
    let programs = crate::hook::Commands::parse(commands.as_deref())
        .map(|c| c.builder)
        .unwrap_or_else(|_| vec!["cargo".to_string()]);
    let mounts = [envs, dir.to_path_buf()];
    crate::sandbox::start(choice, &mounts, setup, &programs, &dir.join(".git")).with_context(|| {
        match setup {
            Some(_) => {
                "setting up the sandbox with the init agent's script that installs the \
                        stack's programs (the new project's `.paja/setup`, not yet committed)"
            }
            None => "setting up the sandbox for the new project",
        }
    })
}

/// Run the skeleton agent in `dir`, a fresh repository with no commit, and wait for it to finish: it
/// writes the files and leaves them uncommitted. Nothing in it is on a default branch yet,
/// so the agent's harness and `.paja/commands` come from an empty commit made for it (no branch
/// points at it), and `programs`, the stack's tools, are what it may run besides local git. In a
/// sandbox, `setup` installs them (the skeleton's `.paja/setup`; Rust without one).
pub fn skeleton_agent(
    home: &Home,
    dir: &Path,
    programs: &[String],
    setup: Option<&str>,
    prompt: &str,
) -> Result<()> {
    let tree = git(dir, &["write-tree"])?;
    let base = git(
        dir,
        &[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@localhost",
            "commit-tree",
            &tree,
            "-m",
            "empty",
        ],
    )?;
    let env = Env {
        name: "init".to_string(),
        repo: dir.to_path_buf(),
        path: dir.to_path_buf(),
        branch: git(dir, &["symbolic-ref", "--short", "HEAD"])?,
        base_commit: base.clone(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    };
    let sandbox = crate::sandbox::enter(clone_sandbox(home, dir, setup)?);
    let models = Models::default();
    let request = Request::new(
        &env,
        &base,
        &models,
        "init",
        prompt,
        Access::Skeleton(programs),
    );
    let result = ClaudeCode::new(home)
        .run(&request)
        .and_then(|a| a.finished());
    if let Ok(answer) = &result {
        let said = problems::said(answer, Reports::Line);
        problems::report_outside(home, dir, None, "init", &said, answer.spent.as_ref());
    }
    drop(sandbox);
    result?;
    // The agent may run local git, but the skeleton must stay uncommitted on the new branch:
    // a commit would hide its files from the next step, and another branch would push nothing.
    let branch = git(dir, &["symbolic-ref", "--short", "HEAD"]).unwrap_or_default();
    let unborn = git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_err();
    if branch != env.branch || !unborn {
        bail!(
            "the init agent committed or switched branches in {} (it must leave the skeleton \
             uncommitted on `{}`), so nothing was committed; to avoid it, use a stack with a built-in \
             skeleton (rust, node, python), which needs no init agent",
            dir.display(),
            env.branch
        );
    }
    Ok(())
}

/// A skeleton check that failed, or the setup script before it: its command and output, and
/// whether a sandbox ran the setup script, so a fixed script could change the result.
#[derive(Debug)]
pub struct SkeletonFailure {
    pub output: String,
    pub set_up: bool,
}

/// Run `checks` in `dir` the way Vasara runs them, in a sandbox set up by `setup` as the skeleton's
/// agent was, and return the first failure, or None when they all pass. A `setup` that fails in
/// the sandbox ([`crate::sandbox::SetupFailed`]) is a failure too, with what the script printed
/// (its `output`, without the default-branch fix) as output.
pub fn skeleton_checks(
    home: &Home,
    dir: &Path,
    checks: &[String],
    setup: Option<&str>,
) -> Result<Option<SkeletonFailure>> {
    let guard = GitGuard::new(dir)?;
    let choice = choose_backend()?;
    let set_up = choice.runs_setup();
    let started = match start_clone(home, dir, setup, &choice) {
        Ok(started) => started,
        Err(err) => {
            // The script ran with the folder mounted, so its git data is checked either way.
            guard.check("the init agent's setup script")?;
            // A new project has no default branch to fix it on: only what the script printed.
            let Some(failed) = err.downcast_ref::<crate::sandbox::SetupFailed>() else {
                return Err(err);
            };
            let output = format!("the setup script failed: {}", failed.output);
            return Ok(Some(SkeletonFailure { output, set_up }));
        }
    };
    let sandbox = crate::sandbox::enter(started);
    let result = run_checks(dir, checks);
    drop(sandbox);
    guard.check("Vasara's checks")?;
    Ok(result?.map(|failed| SkeletonFailure {
        output: failed.feedback(),
        set_up,
    }))
}

/// The scratch repository's folder name for one `scratch_agent` call: the process id and a
/// count, so two calls at once in one long-lived `paja mcp` never share (and wipe) one folder.
fn scratch_name() -> String {
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("scratch-{}-{n}", std::process::id())
}

/// Run the init agent with no repository to read (the programs a generated skeleton needs): it
/// starts in an empty scratch repository ([`in_scratch`]) with no file or command it may use, and
/// answers from the prompt alone.
pub fn scratch_agent(home: &Home, prompt: &str, schema: &Value) -> Result<Value> {
    in_scratch(home, |env, base| {
        let sandbox = crate::sandbox::enter(start_sandbox(home, &env.repo, base)?);
        let models = Models::default();
        // No file to read and no command but one that prints the folder.
        let request = Request::new(env, base, &models, "init", prompt, Access::Nothing);
        let out = answer_of(home, &ClaudeCode::new(home), &request.schema(schema));
        drop(sandbox);
        out
    })
}

/// Call `run` with an environment for an agent that has no repository to read: an empty scratch
/// repository with one empty commit (`base`), made under the home's `envs` folder, which a
/// sandbox can reach, and removed afterwards.
pub(super) fn in_scratch<T>(home: &Home, run: impl FnOnce(&Env, &str) -> Result<T>) -> Result<T> {
    let envs = home.envs_dir();
    let dir = envs.join(scratch_name());
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| {
            format!(
                "removing {}; delete it by hand and run again",
                dir.display()
            )
        })?;
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let result = (|| {
        git(&dir, &["init", "-q"])?;
        git(
            &dir,
            &[
                "-c",
                "user.name=paja",
                "-c",
                "user.email=paja@localhost",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "empty",
            ],
        )?;
        let base = git(&dir, &["rev-parse", "HEAD"])?;
        let env = Env {
            name: "init".to_string(),
            repo: dir.clone(),
            path: dir.clone(),
            branch: git(&dir, &["symbolic-ref", "--short", "HEAD"])?,
            base_commit: base.clone(),
            port_base: 0,
            port_count: 0,
            created_ms: 0,
        };
        run(&env, &base)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_scratch_call_gets_its_own_scratch_folder() {
        let (a, b) = (super::scratch_name(), super::scratch_name());
        assert_ne!(a, b);
        let pid = format!("scratch-{}-", std::process::id());
        assert!(a.starts_with(&pid) && b.starts_with(&pid), "{a} {b}");
    }
}
