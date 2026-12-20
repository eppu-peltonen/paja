//! The deny-list hook as Claude Code runs it: the settings that put every tool call through
//! `paja hook`, the hook's command line, and the self-test it passes before any agent starts;
//! and the progress hook after each call, which tells the agent how many turns it has used; and
//! for a builder, the stop hook (`stop.rs`).

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

mod confine;
mod stop;
pub(super) use stop::{after_session, stop_marked, stopped_in};

/// `paja hook`: the stop hook with Mestari's configuration file (`--stop <file>`), else the
/// deny-list hook ([`leima::hook::run`]). Exits as Claude Code reads a hook's answer.
pub fn hook(args: leima::hook::Args) -> std::process::ExitCode {
    match &args.stop {
        // `--stop` with no file (`leima hook --stop`'s form): there is no configuration to
        // judge by, and a hook that let the session stop would check nothing.
        Some(config) if config.as_os_str() == "-" => {
            // Claude Code's input taken whole, as every hook does, so its writer never meets a
            // pipe closed under it.
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut String::new());
            eprintln!(
                "error: `paja hook --stop` needs the configuration file Mestari wrote \
                 (`paja hook --stop <file>`); for the quick check with no configuration, \
                 point the Stop hook at `leima hook --stop`"
            );
            std::process::ExitCode::FAILURE
        }
        Some(config) => stop::stop_hook(config),
        None => leima::hook::run(args),
    }
}

use super::hook_binary;
use crate::home::Home;

/// Keeps stamp directory names unique within one process.
static STAMPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What the hook lets one agent do besides local git and reading: the programs it may run, and
/// the names besides the built-in ones it may never write (`.paja/protected` on the default
/// branch).
pub(in crate::mestari) struct Allowed<'a> {
    pub(in crate::mestari) programs: &'a [String],
    pub(in crate::mestari) protected: &'a [String],
}

/// The agent a session's hooks are for: the programs it may run when given (for a repository
/// with no `.paja/commands` yet), whether it only reads, its turn limit, and whether the quick
/// checks run when it stops (a builder's session).
pub(super) struct HookedAgent<'a> {
    pub(super) programs: Option<&'a [String]>,
    pub(super) read_only: bool,
    pub(super) max_turns: u32,
    pub(super) quick: bool,
}

/// [`hook_settings`] for `agent` in `root`, with the programs `.paja/commands` on `base` lists
/// for its role unless it was given its own, and the names `.paja/protected` on `base` protects;
/// for a builder, with the stop hook when `.paja/quick` is on `base` ([`stop_on`]); and where
/// Claude Code's sandbox confines the agent's commands, its `sandbox` part, letting them write
/// the repository's git directory the run found when it started and `scratch` (the throwaway
/// `PAJA_HOME`), once its self-test passed. Nothing in it is read from the worktree, whose files
/// the commands can change. A file that can't be read or parsed stops the agent before it
/// starts.
pub(super) fn settings_on(
    home: &Home,
    root: &Path,
    base: &str,
    agent: &HookedAgent,
    scratch: &Path,
) -> Result<(String, PathBuf, PathBuf)> {
    let reach = crate::sandbox::agent_reach();
    let writable = match &reach {
        Some(reach) => {
            confine::self_test(reach)?;
            confine::writable(reach, scratch)
        }
        None => Vec::new(),
    };
    let (hooks, stamp, exe) = hook_settings_for(home, root, base, agent)?;
    let settings = confine::agent_settings(hooks, reach.as_ref(), root, &writable);
    Ok((settings.to_string(), stamp, exe))
}

/// [`hook_settings`] for `agent` in `root`, as [`settings_on`] gives them.
fn hook_settings_for(
    home: &Home,
    root: &Path,
    base: &str,
    agent: &HookedAgent,
) -> Result<(Value, PathBuf, PathBuf)> {
    let read_only = agent.read_only;
    let kaava = leima::kaava::read(root, base, base)?;
    let programs = match agent.programs {
        Some(given) => given.to_vec(),
        None if read_only => kaava.commands.reviewer,
        None => kaava.commands.builder,
    };
    let protected = kaava.protected;
    let allowed = Allowed {
        programs: &programs,
        protected: &protected,
    };
    let (settings, stamp, exe) =
        hook_settings(root, home, read_only, &allowed, Some(agent.max_turns))?;
    let config = match agent.quick.then(|| stop::config_on(root, base, &programs)) {
        Some(Ok(config)) => config,
        Some(Err(err)) => {
            remove_stamp_dir(&stamp);
            return Err(err);
        }
        None => None,
    };
    match stop_on(settings, &exe, &stamp, config.as_ref()) {
        Ok(settings) => Ok((settings, stamp, exe)),
        Err(err) => {
            remove_stamp_dir(&stamp);
            Err(err)
        }
    }
}

/// `settings` with the stop hook given `config` when there is one, its configuration written
/// beside `stamp`.
fn stop_on(
    mut settings: Value,
    exe: &Path,
    stamp: &Path,
    config: Option<&stop::Config>,
) -> Result<Value> {
    let Some(config) = config else {
        return Ok(settings);
    };
    let dir = stamp
        .parent()
        .context("the hook's stamp has no directory")?;
    stop::add_stop_hook(&mut settings["hooks"], exe, dir, config)?;
    Ok(settings)
}

/// Remove the private directory of `stamp`, with what the stop hook wrote there.
fn remove_stamp_dir(stamp: &Path) {
    if let Some(dir) = stamp.parent() {
        let _ = after_session(dir);
        let _ = std::fs::remove_dir(dir);
    }
}

/// Claude Code settings that run every tool call through `paja hook`, bounded to `root`, and
/// with `progress` (the session's turn limit) the progress hook after each call
/// ([`progress_command`]).
/// Before handing them out, check that the hook really blocks a push and a write to a protected
/// name and allows `git status`; an agent never starts under a hook that doesn't.
pub(in crate::mestari) fn hook_settings(
    root: &Path,
    home: &Home,
    read_only: bool,
    allowed: &Allowed,
    progress: Option<u32>,
) -> Result<(Value, PathBuf, PathBuf)> {
    refuse_hook_policies()?;
    let exe = hook_binary(home)?;
    // The stamp sits in a fresh directory only this user can enter, so nobody can plant it
    // beforehand; creating the directory fails if the name is already taken.
    let private = std::env::temp_dir().join(format!(
        "paja-stamp-{}-{}-{}",
        std::process::id(),
        crate::events::now_ms(),
        STAMPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    crate::platform::create_private_dir(&private)
        .with_context(|| format!("creating the hook's stamp directory {}", private.display()))?;
    let stamp = private.join("stamp");
    // Test the very command Claude Code will run, with a throwaway stamp of its own, so a
    // path the shell reads differently fails here and not on every tool call.
    let trial = private.join("self-test");
    // The shipped command is built once; the trial differs from it in the stamp word only.
    let command = match hook_command(&exe, root, home.root(), &stamp, read_only, allowed) {
        Ok(command) => command,
        Err(err) => {
            let _ = std::fs::remove_dir(&private);
            return Err(err);
        }
    };
    let tested = crate::platform::quote_hook_word(&stamp)
        .and_then(|real| Ok((real, crate::platform::quote_hook_word(&trial)?)))
        .and_then(|(real, fake)| {
            let swapped =
                command.replacen(&format!("--stamp {real}"), &format!("--stamp {fake}"), 1);
            if swapped == command {
                bail!("the hook command `{command}` has no stamp word to test with");
            }
            self_test_hook(&swapped, root, read_only, allowed.protected)
        });
    let _ = std::fs::remove_file(&trial);
    if let Err(err) = tested {
        let _ = std::fs::remove_dir(&private);
        return Err(err);
    }
    // Claude Code's timeout also counts as "allow", so leave the hook's own deadline room.
    let timeout = crate::hook::HOOK_DEADLINE_SECS * 3;
    let mut hooks = json!({
        "PreToolUse": [{
            "matcher": "*",
            "hooks": [{"type": "command", "command": command, "timeout": timeout}]
        }]
    });
    if let Some(cap) = progress {
        let command = match progress_command(&exe, cap) {
            Ok(command) => command,
            Err(err) => {
                let _ = std::fs::remove_dir(&private);
                return Err(err);
            }
        };
        hooks["PostToolUse"] = json!([{
            "matcher": "*",
            "hooks": [{"type": "command", "command": command, "timeout": PROGRESS_TIMEOUT_SECS}]
        }]);
    }
    Ok((json!({ "hooks": hooks }), stamp, exe))
}

/// How long Claude Code waits for the progress hook. It only adds a line, so a slow one is cut
/// off and the session goes on without it.
const PROGRESS_TIMEOUT_SECS: u64 = 10;

/// The shell command Claude Code runs after each tool call: `paja hook --turns <cap>`, which
/// tells the agent how many of its `cap` turns it has used ([`crate::hook::progress`]). It
/// judges nothing; the deny-list hook before the call does.
fn progress_command(exe: &Path, cap: u32) -> Result<String> {
    Ok(format!(
        "{} hook --turns {cap}",
        crate::platform::quote_hook_word(exe)?
    ))
}

/// For `paja run --check`: the deny-list hook a builder would run under passes its self-test in
/// `root`, with the default branch's protected names; returns what it proved. Changes nothing
/// but the hook's binary copy in the home, as a run does.
pub(in crate::mestari) fn check_hook(home: &Home, root: &Path) -> Result<String> {
    // Where the list can't be read (no repository, a malformed file) the Rust names stand in,
    // so the hook itself is still tried; the `protected` check reports what is wrong with it.
    let protected = crate::ahjo::untampered(home, root)
        .and_then(|ok| {
            Ok(match crate::ahjo::default_branch(&ok)? {
                Some((commit, branch)) => {
                    leima::kaava::read(ok.path(), &commit, &branch)?.protected
                }
                None => crate::hook::parse_protected(None)?,
            })
        })
        .or_else(|_| crate::hook::parse_protected(None))?;
    let allowed = Allowed {
        programs: &[],
        protected: &protected,
    };
    let (_, stamp, _) = hook_settings(root, home, false, &allowed, None)?;
    if let Some(dir) = stamp.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    let write = protected
        .first()
        .map(|name| format!("; refuses a write to `{name}`"))
        .unwrap_or_default();
    Ok(format!("blocks `git push` and allows `git status`{write}"))
}

/// For `paja run --check`: where Claude Code's sandbox would confine the agents' commands under
/// `choice`, its self-test passes; returns what it proved, or `None` where it wouldn't confine
/// them.
pub(in crate::mestari) fn check_agent_sandbox(
    choice: &crate::sandbox::Choice,
) -> Result<Option<String>> {
    crate::sandbox::agent_reach_for(choice)
        .map(|reach| confine::self_test(&reach))
        .transpose()
}

/// The shell command Claude Code runs for every tool call. It only blocks on exit 2, so a
/// hook that can't start (127), is killed or fails in any other way must block too.
pub(super) fn hook_command(
    exe: &Path,
    root: &Path,
    home: &Path,
    stamp: &Path,
    read_only: bool,
    allowed: &Allowed,
) -> Result<String> {
    let list = |text: String| crate::platform::quote_hook_word(Path::new(&text));
    Ok(format!(
        "{} hook --root {} --home {} --stamp {}{} --programs {} --protected {} || exit 2",
        crate::platform::quote_hook_word(exe)?,
        crate::platform::quote_hook_word(root)?,
        crate::platform::quote_hook_word(home)?,
        crate::platform::quote_hook_word(stamp)?,
        if read_only { " --read-only" } else { "" },
        list(crate::hook::encode_programs(allowed.programs))?,
        list(crate::hook::encode_protected(allowed.protected))?,
    ))
}

/// Run the hook `command` through the shell, as Claude Code does, and check that it blocks a
/// push (a commit when `read_only`) and a write to the first `protected` name, and allows a
/// build.
pub(super) fn self_test_hook(
    command: &str,
    root: &Path,
    read_only: bool,
    protected: &[String],
) -> Result<()> {
    let (blocked, build) = crate::hook::self_test_inputs(root, read_only, protected);
    let mut blocks = true;
    for call in &blocked {
        let (code, stderr) = run_hook_once(command, call)?;
        blocks &= code == Some(2) && stderr.contains("Blocked by Paja's deny-list");
    }
    let (code, _) = run_hook_once(command, &build)?;
    if !blocks || code != Some(0) {
        bail!(
            "the deny-list hook command `{command}` failed its self-test (it must block `{}`{} \
             and allow `git status`), so no agent will start; rebuild paja from main, and \
             check that every path in the command exists as written",
            if read_only { "git commit" } else { "git push" },
            protected
                .first()
                .map(|name| format!(" and a write to `{name}`"))
                .unwrap_or_default()
        );
    }
    Ok(())
}

/// Managed (administrator) settings load whatever `--setting-sources` says, and two of their
/// keys would silently drop Mestari's hook. Refuse to start agents on such a machine.
fn refuse_hook_policies() -> Result<()> {
    let mut paths = Vec::new();
    for dir in crate::platform::managed_settings_dirs() {
        let dir = dir.as_path();
        paths.push(dir.join("managed-settings.json"));
        // Drop-in files next to it carry the same keys.
        if let Ok(entries) = std::fs::read_dir(dir.join("managed-settings.d")) {
            let mut drop_ins: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .collect();
            drop_ins.sort();
            paths.extend(drop_ins);
        }
    }
    for path in &paths {
        let path = path.display();
        let text = match std::fs::read_to_string(path.to_string()) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "reading Claude Code's managed settings {path}, which could switch off \
                         Paja's deny-list hook; make it readable or run Paja elsewhere"
                    )
                })
            }
        };
        let settings: Value = serde_json::from_str(&text).with_context(|| {
            format!(
                "reading Claude Code's managed settings {path}, which is not valid JSON; ask \
                     the machine's administrator to fix it, or run Paja on another machine"
            )
        })?;
        for key in ["disableAllHooks", "allowManagedHooksOnly"] {
            if settings[key] == Value::Bool(true) {
                bail!(
                    "Claude Code's managed settings ({path}) set `{key}`, which would switch off \
                     Paja's deny-list hook, so no agent will start; ask the machine's \
                     administrator to drop it, or run Paja on another machine"
                );
            }
        }
    }
    Ok(())
}

fn run_hook_once(command: &str, input: &str) -> Result<(Option<i32>, String)> {
    let mut child = crate::platform::hook_shell(command)?
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("starting the deny-list hook command `{command}`"))?;
    // A hook that exits without reading its input is judged by its exit code, not the pipe.
    if let Err(err) = std::io::Write::write_all(
        child.stdin.as_mut().context("the hook's stdin")?,
        input.as_bytes(),
    ) {
        if err.kind() != std::io::ErrorKind::BrokenPipe {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err).with_context(|| {
                format!(
                    "sending the self-test to the deny-list hook command `{command}`; rebuild \
                     paja from main"
                )
            });
        }
    }
    drop(child.stdin.take());
    // Drain stderr while waiting, so a chatty hook can't fill the pipe and look hung.
    let mut stderr = child.stderr.take().context("the hook's stderr")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stderr, &mut text);
        text
    });
    // The hook blocks itself after its deadline; anything longer is a hung binary.
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(crate::hook::HOOK_DEADLINE_SECS + 10);
    while child
        .try_wait()
        .inspect_err(|_| {
            let _ = child.kill();
        })
        .with_context(|| format!("waiting for the deny-list hook command `{command}`"))?
        .is_none()
    {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "the deny-list hook command `{command}` hung in its self-test, so no agent \
                 will start; rebuild paja from main"
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let code = child
        .wait()
        .with_context(|| format!("waiting for the deny-list hook command `{command}`"))?
        .code();
    Ok((code, reader.join().unwrap_or_default()))
}
