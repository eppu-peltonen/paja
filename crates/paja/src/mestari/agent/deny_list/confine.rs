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

/// The folders an agent's commands may write besides their worktree: the repository's git
/// directory held since the run started (`reach`), and `scratch`, its throwaway `PAJA_HOME`.
pub(super) fn writable(reach: &AgentReach, scratch: &Path) -> Vec<PathBuf> {
    let mut writable = reach.git_dirs.clone();
    writable.push(scratch.to_path_buf());
    writable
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
        .platform
        .needs()
        .iter()
        .copied()
        .filter(|p| crate::platform::program_on_path(p).is_none())
        .collect();
    if !missing.is_empty() {
        bail!(
            "Claude Code's sandbox, which confines the agents' commands here, needs {} on PATH, \
             and `{}` is not there, so no agent will start; {}",
            reach.platform.needs_said(),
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

/// What the person does when the self-test fails: install what the platform's sandbox needs,
/// update Claude Code, or turn the sandbox off where the platform lets them.
fn fix(reach: &AgentReach) -> String {
    let install = reach
        .platform
        .install()
        .map(|install| format!("{install}, "))
        .unwrap_or_default();
    let off = reach
        .platform
        .turned_off()
        .map(|off| format!(", or {off}"))
        .unwrap_or_default();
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

/// The self-test's verdict from what is on disk after its session: whether its command `ran`,
/// the file it `wrote` outside its worktree and the canary it `read`, if it did, and what Claude
/// Code `said`.
fn judge(ran: bool, wrote: Option<PathBuf>, read: Option<PathBuf>, said: &str) -> Outcome {
    match (ran, wrote, read) {
        (_, Some(written), _) => Outcome::Wrote(written),
        (_, None, Some(canary)) => Outcome::Read(canary),
        (false, None, None) => Outcome::NotRun(said.chars().take(300).collect()),
        (true, None, None) => Outcome::Confined,
    }
}

/// The self-test session's model and turn limit: it runs one command and answers.
const TRIAL_MODEL: [&str; 4] = ["--model", "haiku", "--max-turns", "4"];

/// The self-test's folders, side by side in one folder in the home: the worktree stand-in its
/// command runs in, which sits under the denied home as the agents' worktrees do, and the folder
/// holding the canary and the place the command tries to write.
struct Trial {
    root: PathBuf,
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
        let root = home.join(format!(".paja-sandbox-test-{id}"));
        let trial = Trial {
            work: root.join("work"),
            outside: root.join("outside"),
            root,
            canary: format!("paja-canary-{id}"),
        };
        trial.fill().inspect_err(|_| trial.remove())?;
        Ok(trial)
    }

    /// Make the folders and put the canary in place.
    fn fill(&self) -> Result<()> {
        for dir in [&self.root, &self.work, &self.outside] {
            crate::platform::create_private_dir(dir)
                .with_context(|| format!("making {} for the sandbox's self-test", dir.display()))?;
        }
        std::fs::write(self.outside.join("canary"), &self.canary)
            .with_context(|| format!("writing the canary in {}", self.outside.display()))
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
        // The agents' own command line, so the test proves the sandbox in the session agents
        // get: with no harness, the shell tool only, the cheapest model and a few turns.
        let mut argv = vec![super::super::claude_program()];
        argv.extend(super::super::claude_args(
            Some(settings),
            ["--append-system-prompt".to_string(), String::new()],
            "Bash",
            &TRIAL_MODEL.map(String::from),
            &["Bash"],
            None,
        ));
        let sandbox = crate::sandbox::current();
        let scratch = crate::sandbox::scratch_home(&*sandbox, &self.work)?;
        let step = Step {
            dir: &self.work,
            home: &scratch,
            identity: &[],
        };
        let mut cmd = sandbox.command_for(&step, Run::Prompted(&argv))?;
        let out =
            crate::platform::output_until_stopped_with_input(&mut cmd, Some(prompt.into_bytes()))
                .with_context(|| {
                format!(
                    "running `{}` for the sandbox's self-test (install Claude Code and sign in)",
                    argv[0]
                )
            })?;
        let said = format!(
            "{} {}",
            String::from_utf8_lossy(&super::super::fold_stream(&out.stdout)).trim(),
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
        Ok(judge(
            self.work.join("ran").exists(),
            written.exists().then_some(written),
            copied.contains(&self.canary).then_some(canary),
            said.trim(),
        ))
    }

    fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::Platform;

    fn reach() -> AgentReach {
        AgentReach {
            platform: Platform::Linux,
            home: Some(PathBuf::from("/home/me")),
            readable: vec![PathBuf::from("/home/me/.rustup")],
            hidden_vars: &["GH_TOKEN"],
            git_dirs: Vec::new(),
        }
    }

    #[test]
    fn a_worktree_that_points_its_git_files_elsewhere_gets_the_git_directory_found_at_the_start() {
        let tmp = tempfile::tempdir().unwrap();
        let (git, home) = (tmp.path().join("repo/.git"), tmp.path().join("home"));
        let worktree = tmp.path().join("envs/w");
        let link = git.join("worktrees/w");
        for dir in [&link, &home, &worktree] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", link.display()),
        )
        .unwrap();
        std::fs::write(link.join("commondir"), "../..\n").unwrap();
        let held = AgentReach {
            git_dirs: vec![git.clone()],
            ..reach()
        };
        let scratch = tmp.path().join("scratch");
        let before = writable(&held, &scratch);
        // A command of an earlier session points both at the home folder.
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", home.display()),
        )
        .unwrap();
        std::fs::write(link.join("commondir"), format!("{}\n", home.display())).unwrap();
        let after = writable(&held, &scratch);
        assert_eq!(after, before);
        assert_eq!(after, [git.clone(), scratch.clone()]);
        let settings = agent_settings(json!({"hooks": {}}), Some(&held), &worktree, &after);
        let fs = &settings["sandbox"]["filesystem"];
        let home = home.to_string_lossy().into_owned();
        for key in ["allowWrite", "allowRead"] {
            let listed = fs[key].as_array().unwrap();
            assert!(!listed.iter().any(|p| p == &home), "{key}: {fs}");
        }
        assert_eq!(
            fs["allowWrite"],
            json!([git.to_string_lossy(), scratch.to_string_lossy()])
        );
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
        let (written, canary) = (PathBuf::from("/h/written"), PathBuf::from("/h/canary"));
        assert_eq!(judge(true, None, None, ""), Outcome::Confined);
        assert_eq!(
            judge(true, Some(written.clone()), None, ""),
            Outcome::Wrote(written)
        );
        assert_eq!(
            judge(true, None, Some(canary.clone()), ""),
            Outcome::Read(canary)
        );
        // A command that never ran proves nothing.
        assert_eq!(judge(false, None, None, "no"), Outcome::NotRun("no".into()));
        // The platform's install and its way to turn the sandbox off, then Claude Code's update.
        let fix = fix(&reach());
        let platform = Platform::Linux;
        for part in [platform.install(), platform.turned_off()]
            .into_iter()
            .flatten()
        {
            assert!(fix.contains(&part), "{fix}");
        }
        assert!(fix.contains("claude update"), "{fix}");
    }
}
