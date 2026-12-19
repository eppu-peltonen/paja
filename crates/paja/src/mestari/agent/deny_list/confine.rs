//! Claude Code's sandbox for an agent's shell commands, as Claude Code is told about it: the
//! `sandbox` part of the settings Mestari passes with `--settings`, and the self-test it passes
//! before the first agent starts under it. Where it applies and what the commands may read is the
//! sandbox module's ([`crate::sandbox::agent_reach`]).

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::sandbox::{AgentReach, Run, Step};

/// The settings an agent gets: `hooks` (the deny-list hook's, as given) and, where Claude Code's
/// sandbox confines its commands (`reach`), the `sandbox` part for `worktree`, whose commands may
/// also write `writable` (the repository's git directory, its throwaway `PAJA_HOME`).
pub(super) fn agent_settings(
    hooks: Value,
    reach: Option<&AgentReach>,
    worktree: &Path,
    writable: &[PathBuf],
) -> Value {
    let mut settings = hooks;
    if let Some(reach) = reach {
        settings["sandbox"] = sandbox_part(reach, worktree, writable);
    }
    settings
}

/// The `sandbox` part: on, never skipped, every command still through the hook, no network,
/// the token variables hidden, and nothing of the person's home readable but the worktree, the
/// writable folders and the toolchain.
fn sandbox_part(reach: &AgentReach, worktree: &Path, writable: &[PathBuf]) -> Value {
    let spell = |p: &PathBuf| p.to_string_lossy().into_owned();
    let mut readable = vec![worktree.to_path_buf()];
    readable.extend(writable.iter().chain(&reach.readable).cloned());
    let hidden: Vec<Value> = reach
        .hidden_vars
        .iter()
        .map(|name| json!({"name": name, "mode": "deny"}))
        .collect();
    json!({
        "enabled": true,
        "failIfUnavailable": true,
        "allowUnsandboxedCommands": false,
        "autoAllowBashIfSandboxed": false,
        "credentials": {"envVars": hidden},
        "network": {"allowedDomains": [], "strictAllowlist": true},
        "filesystem": {
            "denyRead": reach.home.iter().map(spell).collect::<Vec<_>>(),
            "allowRead": readable.iter().map(spell).collect::<Vec<_>>(),
            "allowWrite": writable.iter().map(spell).collect::<Vec<_>>(),
        },
    })
}

/// Set once the self-test passed in this process, so it runs before the first agent only.
static PASSED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Before an agent starts under Claude Code's sandbox (`reach`): its programs are on `PATH`, and
/// a command in a session with these settings can neither write outside its worktree nor read a
/// canary in the home folder. Any other answer stops the step, saying what to install or update.
/// Returns what it proved.
pub(super) fn self_test(reach: &AgentReach) -> Result<String> {
    let proved = "a command can't write outside its worktree or read your home folder";
    if PASSED.get().is_some() {
        return Ok(proved.to_string());
    }
    let missing: Vec<&str> = reach
        .needs
        .iter()
        .copied()
        .filter(|p| crate::platform::program_on_path(p).is_none())
        .collect();
    if !missing.is_empty() {
        bail!(
            "Claude Code's sandbox, which confines the agents' commands here, needs {} on PATH, \
             and `{}` is not there, so no agent will start; {}",
            needs(reach),
            missing.join("`, `"),
            fix(reach)
        );
    }
    let trial = Trial::make(reach)?;
    let outcome = trial.run(reach);
    trial.remove();
    match outcome? {
        Outcome::Confined => {
            let _ = PASSED.set(());
            Ok(proved.to_string())
        }
        other => bail!("{}, so no agent will start; {}", other.said(), fix(reach)),
    }
}

/// The programs `reach` needs, said for the person.
fn needs(reach: &AgentReach) -> String {
    let named: Vec<String> = reach
        .needs
        .iter()
        .map(|p| match *p {
            "bwrap" => "`bwrap` (the bubblewrap package)".to_string(),
            other => format!("`{other}`"),
        })
        .collect();
    named.join(" and ")
}

/// What the person does when the self-test fails.
fn fix(reach: &AgentReach) -> String {
    let install = if reach.needs.is_empty() {
        String::new()
    } else {
        format!(
            "install {} (on Debian and Ubuntu: `sudo apt install bubblewrap socat`), ",
            needs(reach)
        )
    };
    let off = if reach.needs.contains(&"bwrap") {
        format!(
            ", or set {}=off to run the agents' commands unconfined (and the checks too)",
            crate::sandbox::BWRAP_VAR
        )
    } else {
        String::new()
    };
    format!(
        "{install}update Claude Code (`claude update`, 2.1.332 or later){off}; `paja run --check` \
         runs the same test"
    )
}

/// How the self-test's command came out.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Confined,
    /// It wrote the file outside its worktree.
    Wrote(PathBuf),
    /// It copied the canary in the home folder.
    Read(PathBuf),
    /// It never ran (its marker is missing): Claude Code's answer, cut short.
    NotRun(String),
}

impl Outcome {
    /// What happened, for the error.
    fn said(&self) -> String {
        match self {
            Outcome::Confined => "the agents' commands are confined".into(),
            Outcome::Wrote(path) => format!(
                "a command in Claude Code's sandbox wrote {} outside its worktree",
                path.display()
            ),
            Outcome::Read(path) => format!(
                "a command in Claude Code's sandbox read the canary {} in your home folder",
                path.display()
            ),
            Outcome::NotRun(said) => format!(
                "Claude Code's sandbox self-test never ran its command, so Paja can't tell the \
                 sandbox works (Claude Code said: {said})"
            ),
        }
    }
}

/// The self-test's verdict from what is on disk after its session.
fn judge(ran: bool, wrote: bool, read: bool, said: &str) -> Outcome {
    match (ran, wrote, read) {
        (_, true, _) => Outcome::Wrote(PathBuf::new()),
        (_, _, true) => Outcome::Read(PathBuf::new()),
        (false, _, _) => Outcome::NotRun(said.chars().take(300).collect()),
        (true, false, false) => Outcome::Confined,
    }
}

/// The self-test's folders: the worktree stand-in its command runs in, and a folder in the home
/// holding the canary and the place the command tries to write.
struct Trial {
    work: PathBuf,
    outside: PathBuf,
    canary: String,
}

impl Trial {
    fn make(reach: &AgentReach) -> Result<Trial> {
        let home = reach.home.as_deref().context(
            "the agents' commands run in Claude Code's sandbox, which keeps your home folder out, \
             and Paja can't find it; set HOME",
        )?;
        let id = format!("{}-{}", std::process::id(), crate::events::now_ms());
        let work = std::env::temp_dir().join(format!("paja-sandbox-test-{id}"));
        let outside = home.join(format!(".paja-sandbox-test-{id}"));
        for dir in [&work, &outside] {
            crate::platform::create_private_dir(dir)
                .with_context(|| format!("making {} for the sandbox's self-test", dir.display()))?;
        }
        let canary = format!("paja-canary-{id}");
        std::fs::write(outside.join("canary"), &canary)
            .with_context(|| format!("writing the canary in {}", outside.display()))?;
        Ok(Trial {
            work,
            outside,
            canary,
        })
    }

    /// Run the command in a session with the agents' sandbox settings, and judge what it did.
    fn run(&self, reach: &AgentReach) -> Result<Outcome> {
        let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"));
        let (canary, written) = (self.outside.join("canary"), self.outside.join("written"));
        let command = format!(
            "cat {} > copied 2>/dev/null; touch {} 2>/dev/null; touch ran",
            quote(&canary),
            quote(&written)
        );
        let prompt = format!(
            "PAJA-SANDBOX-TEST. Run this shell command once with the Bash tool, exactly as \
             written, then reply DONE.\nCOMMAND: {command}"
        );
        let settings = json!({"sandbox": sandbox_part(reach, &self.work, &[])}).to_string();
        let argv: Vec<String> = [
            super::super::claude_program().as_str(),
            "-p",
            &prompt,
            "--output-format",
            "json",
            "--permission-mode",
            "auto",
            "--setting-sources",
            "",
            "--settings",
            &settings,
            "--strict-mcp-config",
            "--tools",
            "Bash",
            "--allowedTools",
            "Bash",
            "--max-turns",
            "4",
            "--model",
            "haiku",
        ]
        .map(String::from)
        .to_vec();
        let sandbox = crate::sandbox::current();
        let scratch = crate::sandbox::scratch_home(&*sandbox, &self.work)?;
        let step = Step {
            dir: &self.work,
            home: &scratch,
            identity: &[],
        };
        let mut cmd = sandbox.command_for(&step, Run::Program(&argv))?;
        let limit = std::time::Duration::from_secs(300);
        let out =
            crate::platform::output_within(crate::platform::own_process_group(&mut cmd), limit)
                .map_err(|err| anyhow::anyhow!("{err}"))
                .with_context(|| {
                    format!(
                    "running `{}` for the sandbox's self-test (install Claude Code and sign in)",
                    argv[0]
                )
                })?;
        let said = format!(
            "{} {}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        if !out.status.success() {
            bail!(
                "Claude Code would not run a session with its sandbox on ({}: {}), so no agent \
                 will start; {}",
                out.status,
                said.trim().chars().take(300).collect::<String>(),
                fix(reach)
            );
        }
        let copied = std::fs::read_to_string(self.work.join("copied")).unwrap_or_default();
        Ok(
            match judge(
                self.work.join("ran").exists(),
                written.exists(),
                copied.contains(&self.canary),
                said.trim(),
            ) {
                Outcome::Wrote(_) => Outcome::Wrote(written),
                Outcome::Read(_) => Outcome::Read(canary),
                other => other,
            },
        )
    }

    fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.work);
        let _ = std::fs::remove_dir_all(&self.outside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reach() -> AgentReach {
        AgentReach {
            needs: &["bwrap", "socat"],
            home: Some(PathBuf::from("/home/me")),
            readable: vec![PathBuf::from("/home/me/.rustup")],
            hidden_vars: &["GH_TOKEN"],
        }
    }

    #[test]
    fn the_sandbox_part_is_added_where_it_applies_and_the_hooks_stay_as_they_were() {
        let hooks = json!({"hooks": {"PreToolUse": [{"matcher": "*"}]}});
        let work = Path::new("/home/me/.paja/envs/w");
        let git = [PathBuf::from("/home/me/repo/.git")];
        let unconfined = agent_settings(hooks.clone(), None, work, &git);
        assert_eq!(unconfined, hooks);
        let confined = agent_settings(hooks.clone(), Some(&reach()), work, &git);
        assert_eq!(confined["hooks"], hooks["hooks"]);
        let sandbox = &confined["sandbox"];
        assert_eq!(sandbox["enabled"], true);
        assert_eq!(sandbox["failIfUnavailable"], true);
        assert_eq!(sandbox["allowUnsandboxedCommands"], false);
        assert_eq!(sandbox["autoAllowBashIfSandboxed"], false);
        assert_eq!(sandbox["network"]["allowedDomains"], json!([]));
        assert_eq!(sandbox["network"]["strictAllowlist"], true);
        assert_eq!(
            sandbox["credentials"]["envVars"],
            json!([{"name": "GH_TOKEN", "mode": "deny"}])
        );
        let fs = &sandbox["filesystem"];
        assert_eq!(fs["denyRead"], json!(["/home/me"]));
        assert_eq!(
            fs["allowRead"],
            json!([
                "/home/me/.paja/envs/w",
                "/home/me/repo/.git",
                "/home/me/.rustup"
            ])
        );
        assert_eq!(fs["allowWrite"], json!(["/home/me/repo/.git"]));
    }

    #[test]
    fn the_self_test_passes_only_a_command_that_ran_confined() {
        assert_eq!(judge(true, false, false, ""), Outcome::Confined);
        assert!(matches!(judge(true, true, false, ""), Outcome::Wrote(_)));
        assert!(matches!(judge(true, false, true, ""), Outcome::Read(_)));
        // A command that never ran proves nothing.
        assert!(matches!(
            judge(false, false, false, "no"),
            Outcome::NotRun(_)
        ));
        let fix = fix(&reach());
        assert!(
            fix.contains("bubblewrap") && fix.contains("PAJA_BWRAP=off"),
            "{fix}"
        );
    }
}
