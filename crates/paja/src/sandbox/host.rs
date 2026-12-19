//! The host: agents and checks run directly, as this user, without the easy ways to the owner's
//! credentials ([`without_credentials`]), with a throwaway `PAJA_HOME` made for each step and
//! the deny-list hook guarding the agents' tool calls.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use super::git_dir::{self, kept_out, GivenTo};
use super::{agent_commands, AgentReach, Backend, Run, Sandbox, Step, Why, PASSED_VAR};

/// Agents and checks on the host, chosen for `why` (`off` or `not_found`).
#[derive(Clone, Debug)]
pub(super) struct Host {
    why: Why,
    /// What the agents' commands reach in Claude Code's sandbox, where it confines them.
    agent: Option<AgentReach>,
}

impl Host {
    /// The host for a run of the repository whose git directory is `git_dir`, found from the
    /// repository's own path when the run started. Where Claude Code's sandbox confines the
    /// agents' commands, they may write it, so it is checked here and held for the whole run:
    /// never read again from files their commands can change (a worktree's `.git`, a
    /// `commondir`). One that isn't a git directory, or is or holds a home, stops the run.
    pub(super) fn start(why: Why, git_dir: &Path) -> Result<Host> {
        let agent = match agent_commands::reach_for(Backend::Host, Vec::new()) {
            Some(reach) => {
                let or = reach.platform.turned_off();
                let given = GivenTo {
                    who: "the agents' commands in Claude Code's sandbox can't be given it to write",
                    or: or.as_deref(),
                };
                let git_dirs = git_dir::checked(git_dir, &kept_out(), &given)?;
                Some(AgentReach { git_dirs, ..reach })
            }
            None => None,
        };
        Ok(Host { why, agent })
    }

    /// The host where no run started one ([`Host::start`]): the agents' commands, where they are
    /// confined, may write no git directory.
    pub(super) fn unstarted(why: Why) -> Host {
        let agent = agent_commands::reach_for(Backend::Host, Vec::new());
        Host { why, agent }
    }

    /// The host only to run commands with ([`Sandbox::command_for`]), as `bwrap` runs agents.
    pub(super) fn running(why: Why) -> Host {
        Host { why, agent: None }
    }
}

impl Sandbox for Host {
    fn backend(&self) -> Backend {
        Backend::Host
    }

    fn why(&self) -> Why {
        self.why
    }

    fn kept_home(&self) -> Option<PathBuf> {
        None
    }

    fn command_for(&self, step: &Step<'_>, run: Run<'_>) -> Result<Command> {
        let mut cmd = match run {
            Run::Program(argv) | Run::Prompted(argv) => {
                let (program, args) = argv
                    .split_first()
                    .context("no program was given to run on the host")?;
                let mut cmd = crate::platform::command(program);
                cmd.args(args);
                cmd
            }
            Run::Script(script) => crate::platform::shell(script)?,
        };
        cmd.current_dir(step.dir);
        without_credentials(&mut cmd, step.home.path(), step.identity.to_vec());
        Ok(cmd)
    }

    fn spelled_inside(&self, _path: &Path) -> Result<Option<String>> {
        Ok(None)
    }

    fn reaches_host_files(&self) -> bool {
        true
    }

    fn agent_reach(&self) -> Option<AgentReach> {
        self.agent.clone()
    }

    fn has_transcript(&self, _id: &str) -> bool {
        true
    }

    fn sign_in_hint(&self) -> Option<String> {
        None
    }
}

/// A fresh scratch directory for work in `near`, in the temporary directory.
pub(super) fn scratch_dir(near: &Path) -> Result<PathBuf> {
    // A fresh directory only this user can enter; creating it fails if the name is taken, so
    // nobody can prepare it beforehand.
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "paja-agent-{}-{}-{}",
        std::process::id(),
        crate::events::now_ms(),
        COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::create_dir_all(std::env::temp_dir());
    crate::platform::create_private_dir(&dir).with_context(|| {
        format!(
            "creating a scratch home {} for work in {}; check that the temporary \
                 directory (TMPDIR, or TEMP on Windows) exists and is writable",
            dir.display(),
            near.display()
        )
    })?;
    Ok(dir)
}

/// Give `cmd` a throwaway PAJA_HOME (`scratch`) and keep GitHub Mestari's: take away the easy
/// ways an agent, or the code it wrote, could reach it (tokens, the SSH agent, gh's stored
/// login, git's credential helpers and askpass programs, and registry tokens). Agents keep
/// the owner's `HOME`, which Claude Code needs to sign in, so code they run can still read
/// credential files there (`.netrc`, say), and a token written into the remote's URL is not
/// covered. Determined code run by `cargo test` is the sandbox's job.
pub fn without_credentials(cmd: &mut Command, scratch: &Path, git_identity: Vec<(&str, String)>) {
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("GIT_CONFIG_")
            || name.starts_with("CARGO_REGISTRIES_") && name.ends_with("_TOKEN")
        {
            cmd.env_remove(name.as_ref());
        }
    }
    cmd.env("PAJA_HOME", scratch)
        // Replacement refs would let code show the reviewer a different history.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        // A pool's choice for its worker's backend is the worker's alone (`main` already took it).
        .env_remove(PASSED_VAR)
        .env_remove("PAJA_GH")
        .env_remove("SSH_AUTH_SOCK")
        .env("GH_CONFIG_DIR", scratch)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS", "false")
        .env("GIT_SSH_COMMAND", "false")
        // Configuration from the environment comes last, and an empty helper clears the list
        // so far, so no credential helper from the repository's own config runs either.
        .env("GIT_CONFIG_COUNT", "3")
        .env("GIT_CONFIG_KEY_0", "credential.helper")
        .env("GIT_CONFIG_VALUE_0", "")
        // The graft file above is turned off on purpose: without this, every git command
        // prints a deprecation hint about it, and a failing check's output is buried in them.
        .env("GIT_CONFIG_KEY_2", "advice.graftFileDeprecated")
        .env("GIT_CONFIG_VALUE_2", "false")
        // Without the global config, commits still need the owner's name and email.
        .envs(git_identity);
    for token in TOKENS {
        cmd.env_remove(token);
    }
}

/// The token variables every step loses ([`without_credentials`]), which Claude Code's sandbox
/// also hides from an agent's commands.
pub(super) const TOKENS: [&str; 5] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "CARGO_REGISTRY_TOKEN",
];
