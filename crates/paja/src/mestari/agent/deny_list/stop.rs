//! The stop hook: when a `build` or `fix` session on Claude Code wants to stop, `paja hook --stop
//! <config>` runs Vasara's structure check and the project's quick checks (`.paja/quick` on the
//! default branch) on the worktree, where Vasara would run them, and sends the session back to fix
//! what fails, so a format or lint failure is fixed in the session that made it. After
//! [`TRIES`] failures it lets the session stop and Vasara judges the commit as ever. Mestari
//! writes the hook's configuration in the session's private directory; the hook keeps its count
//! there, and Mestari reads it when the session ends ([`after_session`]).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::mestari::agent::git_identity;
use crate::mestari::builder::ASK;
use crate::mestari::checks::run_checks_in;
use crate::mestari::git;
use crate::mestari::problems::PROBLEM;
use crate::mestari::read_from_base;
use crate::sandbox::{Backend, Choice, Sandbox, Why};

/// The project's quick checks: one shell command per line, each cheap enough to run every time a
/// builder stops. Read from the default branch; without it there is no stop hook.
pub const QUICK_FILE: &str = ".paja/quick";
/// How many failures in one session send it back; the last lets it stop.
const TRIES: u32 = 3;
/// How long one quick check may run in the hook.
const COMMAND_SECS: u64 = 180;
/// How long the hook's checks may run in all.
const HOOK_SECS: u64 = 300;
/// How long Claude Code waits for the hook: past the hook's own limit, well under its ten minutes.
const CLAUDE_TIMEOUT_SECS: u64 = 360;
/// The hook's configuration and its count, in the session's private directory.
const CONFIG_NAME: &str = "quick.json";
const STATE_NAME: &str = "quick-state.json";
/// What the structure check calls the branch its rules come from.
const BASE_NAME: &str = "the default branch";

/// `.paja/quick`'s commands: one per line, blank lines and `#` comments left out.
pub fn quick_commands(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// What the hook is given: the worktree, the base it compares with, the quick checks and
/// structure rules read from the base, and where the checks run (`bwrap`'s program, or the host).
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::mestari) struct Config {
    root: PathBuf,
    base: String,
    commands: Vec<String>,
    structure: Option<String>,
    bwrap: Option<String>,
    programs: Vec<String>,
    /// How long one check, and all of them, may run, in seconds.
    limits: (u64, u64),
}

/// The stop hook's configuration for a builder in `root` that may run `programs`, when
/// `.paja/quick` is on `base`; `None` without it, or in a sandbox, where no hook runs.
pub(super) fn config_on(root: &Path, base: &str, programs: &[String]) -> Result<Option<Config>> {
    let kaava = leima::kaava::read(root, base, base)?;
    if !kaava.has(leima::kaava::File::Quick) {
        return Ok(None);
    };
    let sandbox = crate::sandbox::current();
    let bwrap = match sandbox.backend() {
        Backend::Host => None,
        Backend::Native => match crate::sandbox::chosen() {
            Choice {
                program: Some(program),
                why: Why::Bwrap,
                ..
            } => Some(program),
            _ => anyhow::bail!(
                "the checks run under `bwrap`, but Paja can't tell which `bwrap` for the stop \
                 hook; set PAJA_BWRAP to its path, or remove {QUICK_FILE} from the default branch"
            ),
        },
        Backend::Sandbox => return Ok(None),
    };
    Ok(Some(Config {
        root: root.to_path_buf(),
        base: base.to_string(),
        commands: kaava.quick.clone(),
        structure: read_from_base(root, base, &kaava.path(leima::kaava::File::Structure))?,
        bwrap,
        programs: programs.to_vec(),
        limits: (COMMAND_SECS, HOOK_SECS),
    }))
}

/// `hooks`, Claude Code's hook settings, with the stop hook given `config`, which is written in
/// `dir`, the session's private directory; `exe` is the hook's binary.
pub(super) fn add_stop_hook(
    hooks: &mut Value,
    exe: &Path,
    dir: &Path,
    config: &Config,
) -> Result<()> {
    let path = dir.join(CONFIG_NAME);
    let text = serde_json::to_string(config).context("writing the stop hook's configuration")?;
    std::fs::write(&path, text)
        .with_context(|| format!("writing the stop hook's configuration {}", path.display()))?;
    let command = format!(
        "{} hook --stop {}",
        crate::platform::quote_hook_word(exe)?,
        crate::platform::quote_hook_word(&path)?
    );
    hooks["Stop"] = json!([{
        "hooks": [{"type": "command", "command": command, "timeout": CLAUDE_TIMEOUT_SECS}]
    }]);
    Ok(())
}

/// What the stop hook did in one session: how many times it sent the session back, and the
/// problems it met (a check out of time, a hook that couldn't run).
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::mestari) struct Stopped {
    pub(in crate::mestari) sent_back: u32,
    pub(in crate::mestari) problems: Vec<String>,
}

/// What the stop hook left in `dir` once the session ended; its files there are removed.
pub(in crate::mestari) fn after_session(dir: &Path) -> Stopped {
    let stopped = read_state(dir);
    let _ = std::fs::remove_file(dir.join(STATE_NAME));
    let _ = std::fs::remove_file(dir.join(CONFIG_NAME));
    stopped
}

/// The key Paja adds to a session's result for what the stop hook did in it ([`Stopped`]).
pub(in crate::mestari) const STOP_KEY: &str = "paja_stop";

/// `result` with what the stop hook did in its session, when it did anything.
pub(in crate::mestari) fn stop_marked(mut result: Value, stopped: Option<Stopped>) -> Value {
    if let Some(stopped) = stopped.filter(|s| *s != Stopped::default()) {
        result[STOP_KEY] = json!(stopped);
    }
    result
}

/// What the stop hook did, as [`stop_marked`] left it in a session's result.
pub(in crate::mestari) fn stopped_in(result: &Value) -> Stopped {
    serde_json::from_value(result[STOP_KEY].clone()).unwrap_or_default()
}

fn read_state(dir: &Path) -> Stopped {
    std::fs::read_to_string(dir.join(STATE_NAME))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// What the hook answers once it judged the session's work.
#[derive(Debug, PartialEq)]
enum Verdict {
    /// Nothing to fix: the session stops.
    Pass,
    /// A check failed: the session goes on, told this.
    SendBack(String),
    /// A check failed for the last time: the session stops, and this line says so.
    GiveUp(String),
}

/// The verdict on `failure` (the failed check's feedback, if one failed) after the session was
/// sent back `sent_back` times.
fn verdict(sent_back: u32, failure: Option<String>) -> Verdict {
    match failure {
        None => Verdict::Pass,
        Some(_) if sent_back + 1 >= TRIES => Verdict::GiveUp(format!(
            "Paja's quick checks failed {TRIES} times in this session, so it stops anyway; \
             Vasara judges the commit."
        )),
        Some(failure) => Verdict::SendBack(format!(
            "Paja's quick checks failed when you stopped (try {} of {TRIES}). Fix this, commit, \
             and finish again:\n\n{failure}",
            sent_back + 1
        )),
    }
}

/// Whether there is nothing to check: no change against the base, or the session's last
/// message asks a question or reports a problem.
fn nothing_to_check(changed: bool, last: Option<&str>) -> bool {
    !changed
        || last.is_some_and(|text| {
            text.lines()
                .map(str::trim_start)
                .any(|line| line.starts_with(ASK) || line.starts_with(PROBLEM))
        })
}

/// The session's last message, from the hook's input `input`: its `last_assistant_message`, or
/// else the last assistant text in the transcript it names.
fn last_message(input: &Value) -> Option<String> {
    if let Some(text) = input["last_assistant_message"].as_str() {
        return Some(text.to_string());
    }
    let transcript = std::fs::read_to_string(input["transcript_path"].as_str()?).ok()?;
    last_in_transcript(&transcript)
}

/// The text of the last assistant message in a Claude Code transcript (JSON lines).
fn last_in_transcript(transcript: &str) -> Option<String> {
    transcript
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["type"] == "assistant")
        .find_map(|entry| {
            let parts: Vec<&str> = entry["message"]["content"]
                .as_array()?
                .iter()
                .filter(|part| part["type"] == "text")
                .filter_map(|part| part["text"].as_str())
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        })
}

/// `paja hook --stop <config>`: judge the session that wants to stop, with Claude Code's input on
/// stdin. 0 lets it stop; 2 sends it back, with what failed on stderr. A hook that can't judge
/// lets the session stop and records why, since Vasara judges the commit anyway.
pub fn stop_hook(config: &Path) -> ExitCode {
    let mut input = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
    let input: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
    let (code, said) = respond(config, &input);
    if let Some(text) = said {
        eprintln!("{text}");
    }
    ExitCode::from(code)
}

/// [`stop_hook`]'s exit code and what it says on stderr, for Claude Code's `input`; it keeps its
/// count beside `config`.
fn respond(config: &Path, input: &Value) -> (u8, Option<String>) {
    let dir = config.parent().unwrap_or(Path::new("."));
    let mut state = read_state(dir);
    let judged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        judge(config, input, &mut state.problems).map(|failure| verdict(state.sent_back, failure))
    }));
    let verdict = match judged {
        Ok(Ok(verdict)) => verdict,
        Ok(Err(err)) => {
            state.problems.push(format!(
                "Paja's stop hook could not run the quick checks: {err:#}"
            ));
            Verdict::Pass
        }
        Err(_) => {
            state
                .problems
                .push("Paja's stop hook panicked while running the quick checks".to_string());
            Verdict::Pass
        }
    };
    let answer = match verdict {
        Verdict::Pass => (0, None),
        Verdict::SendBack(text) => {
            state.sent_back += 1;
            (2, Some(text))
        }
        Verdict::GiveUp(line) => (0, Some(line)),
    };
    if let Ok(text) = serde_json::to_string(&state) {
        let _ = std::fs::write(dir.join(STATE_NAME), text);
    }
    answer
}

/// The failure to send back, if any: the structure check's, else the first quick check's. A check
/// that runs out of time counts as passed, with a problem in `problems`.
fn judge(config: &Path, input: &Value, problems: &mut Vec<String>) -> Result<Option<String>> {
    let started = Instant::now();
    let text = std::fs::read_to_string(config)
        .with_context(|| format!("reading the stop hook's configuration {}", config.display()))?;
    let config: Config = serde_json::from_str(&text)
        .with_context(|| format!("reading the stop hook's configuration {}", config.display()))?;
    if nothing_to_check(changed(&config)?, last_message(input).as_deref()) {
        return Ok(None);
    }
    if let Some(failure) = structure_failure(&config)? {
        return Ok(Some(failure));
    }
    quick_failure(&config, started, problems)
}

/// Whether the worktree differs from the base: a change committed or not, or a new file.
fn changed(config: &Config) -> Result<bool> {
    let diff = git(&config.root, &["diff", "--name-only", &config.base, "--"])?;
    let new = git(
        &config.root,
        &["ls-files", "--others", "--exclude-standard"],
    )?;
    Ok(!diff.trim().is_empty() || !new.trim().is_empty())
}

/// Vasara's structure check of the worktree as it stands, uncommitted edits included, by the
/// rules on the base.
fn structure_failure(config: &Config) -> Result<Option<String>> {
    let Some(text) = &config.structure else {
        return Ok(None);
    };
    let rules = crate::structure::parse(text, BASE_NAME)?;
    let judgement = crate::structure::check_worktree(&config.root, &rules, &config.base)?;
    Ok((!judgement.failed.is_empty()).then(|| crate::structure::feedback(&judgement, BASE_NAME)))
}

/// Where the checks run: under `bwrap` when Vasara's do, else on the host.
fn sandbox_for(config: &Config) -> Result<std::sync::Arc<dyn Sandbox>> {
    let Some(program) = &config.bwrap else {
        return Ok(crate::sandbox::current());
    };
    let choice = Choice {
        program: Some(program.clone()),
        why: Why::Bwrap,
        cause: None,
    };
    let common = git(
        &config.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    crate::sandbox::start(&choice, &[], None, &config.programs, Path::new(&common))
}

/// The first quick check that fails, run where Vasara runs its checks, each within its own time
/// and the hook's.
fn quick_failure(
    config: &Config,
    started: Instant,
    problems: &mut Vec<String>,
) -> Result<Option<String>> {
    let sandbox = sandbox_for(config)?;
    let identity = git_identity(&config.root);
    let (command_secs, hook_secs) = config.limits;
    let hook_ends = started + Duration::from_secs(hook_secs);
    for check in &config.commands {
        let ends = hook_ends.min(Instant::now() + Duration::from_secs(command_secs));
        let mut timed_out = false;
        let checks = std::slice::from_ref(check);
        let failed = run_checks_in(&*sandbox, &config.root, &identity, checks, |cmd| {
            let ended = crate::platform::output_until_stopped_or(cmd, ends)?;
            timed_out = ended.timed_out;
            Ok(ended.output)
        })?;
        if timed_out {
            problems.push(format!(
                "Paja's quick check `{check}` ran out of time in the stop hook ({command_secs} s \
                 a check, {hook_secs} s in all) and counted as passed; make it quicker or take it \
                 out of {QUICK_FILE}"
            ));
            if Instant::now() >= hook_ends {
                return Ok(None);
            }
            continue;
        }
        if let Some(failed) = failed {
            return Ok(Some(failed.feedback()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
