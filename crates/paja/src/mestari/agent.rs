//! Owns how Mestari runs an agent: `claude()` and its stream, the hook settings and self-test,
//! the sandbox glue and `GitGuard`.
//!
//! Used by: `mod`, `arbiter`, `detect`, `plan`, `pool`, `records`, `spec`, `survey`, `triage`,
//! `usage`.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use super::progress::progress;
use super::usage::{record_live, LiveStep, LiveTally, LIVE_EVERY};
use super::{clip, git, git_command, read_from_base, tail};
use crate::ahjo::{Env, Tampered};
use crate::home::Home;

/// `claude`, or the program named by `PAJA_CLAUDE` (tests point it at a fake).
pub(super) fn claude_program() -> String {
    std::env::var("PAJA_CLAUDE").unwrap_or_else(|_| "claude".to_string())
}

/// Which backend agents and checks run in ([`crate::sandbox::choose`]), said on stderr; `None`
/// for the host. Refuses when a chosen sandbox can't start or a detected `sbx` doesn't work.
pub(super) fn choose_backend() -> Result<Option<crate::sandbox::Choice>> {
    let choice = crate::sandbox::choose()?;
    if choice.program.is_none() {
        progress(&format!(
            "{}: agents and checks run as you, behind the deny-list hook only",
            choice.describe()
        ));
        return Ok(None);
    }
    progress(&format!("starting {}", choice.describe()));
    Ok(Some(choice))
}

/// The sandbox agents and checks run in, when one is available or `PAJA_SBX` names one (see
/// [`choose_backend`]). Refuses when it can't start; says so when there is none.
/// `base` is the default branch's commit, which `.paja/setup` is read from.
pub(super) fn start_sandbox(
    home: &Home,
    repo: &Path,
    base: &str,
) -> Result<Option<crate::sandbox::Sbx>> {
    let Some(choice) = choose_backend()? else {
        return Ok(None);
    };
    let envs = home.envs_dir();
    std::fs::create_dir_all(&envs).with_context(|| format!("creating {}", envs.display()))?;
    // The worktrees keep their git data in the repository's own `.git`, which commits need.
    let common = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let setup = read_from_base(repo, base, crate::sandbox::SETUP_FILE)?;
    crate::sandbox::start(
        &choice,
        &sandbox_mounts(envs, PathBuf::from(common)),
        setup.as_deref(),
    )
    .map(Some)
}

/// The folders the sandbox mounts: the home's environments and the repository's git data. Git
/// data already under the environments (an `init` agent's scratch repository) is reachable
/// through them, and a mount of its own would name a folder that is gone once the agent is
/// done, which a sandbox made then would keep asking for.
fn sandbox_mounts(envs: PathBuf, common: PathBuf) -> Vec<PathBuf> {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if canonical(&common).starts_with(canonical(&envs)) {
        vec![envs]
    } else {
        vec![envs, common]
    }
}

/// `argv` run in `sbx`, in `dir`, with the throwaway variables [`without_credentials`] gives
/// code on the host, and nothing else.
pub(super) fn in_sandbox(
    sbx: &crate::sandbox::Sbx,
    dir: &Path,
    identity: Vec<(&str, String)>,
    script_or_argv: Result<&str, &[String]>,
) -> Result<Command> {
    let mut vars = crate::platform::command("env");
    without_credentials(&mut vars, Path::new(crate::sandbox::SCRATCH), identity);
    let env = crate::sandbox::env_of(&vars);
    match script_or_argv {
        Ok(script) => sbx.script(dir, &env, script),
        Err(argv) => sbx.command(dir, &env, argv),
    }
}

/// What a usage check asks: the smallest session that makes Claude Code report the window.
const USAGE_CHECK_PROMPT: &str = "Reply with the single word OK.";

/// How long a usage check may take before it counts as failed.
const USAGE_CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// One tiny headless Claude Code session, only to read the account's usage window from its
/// stream (`rate_limit_event`): no tools at all (`--tools ""`), one turn, the cheapest model,
/// in auto mode with no settings files and no MCP servers, with a throwaway `PAJA_HOME`. It
/// can't run a command or touch a file, so it needs no hook. It runs where the agents run: in
/// the sandbox this thread uses ([`crate::sandbox::active`]), which has its own sign-in and may
/// be signed in to another account than the host, in `envs` (mounted there); else on the host,
/// in an empty scratch folder. Returns the folded result, a failed one (a usage limit)
/// included, since that still reports the window; an error when Claude Code printed no result.
pub(super) fn usage_check_result(envs: &Path) -> Result<Value> {
    let program = claude_program();
    let argv: Vec<String> = [
        program.as_str(),
        "-p",
        USAGE_CHECK_PROMPT,
        "--output-format",
        "stream-json",
        "--verbose",
        // Auto mode, as every agent; with no tools there is nothing for it to allow.
        "--permission-mode",
        "auto",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--tools",
        "",
        "--max-turns",
        "1",
        "--model",
        "haiku",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let sbx = crate::sandbox::active();
    let scratch = Scratch(match &sbx {
        Some(_) => None,
        None => Some(tempfile_dir(&std::env::temp_dir())?),
    });
    let mut cmd = match &sbx {
        Some(sbx) => in_sandbox(sbx, envs, Vec::new(), Err(&argv))?,
        None => {
            let dir = scratch.0.clone().unwrap_or_default();
            let mut cmd = crate::platform::command(&program);
            cmd.current_dir(&dir).args(&argv[1..]);
            without_credentials(&mut cmd, &dir, Vec::new());
            cmd
        }
    };
    // Stopped with everything it started, if it runs past its time.
    crate::platform::own_process_group(&mut cmd);
    let out = crate::platform::output_within(&mut cmd, USAGE_CHECK_LIMIT)
        .with_context(|| format!("running `{program}` to check the usage window"))?;
    drop(scratch);
    if let Some(sbx) = &sbx {
        if crate::sandbox::signed_out(
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        ) {
            bail!("{}", usage_sign_in_hint(sbx));
        }
    }
    let folded = fold_stream(&out.stdout);
    serde_json::from_slice::<Value>(&folded).map_err(|_| {
        let said = String::from_utf8_lossy(&out.stderr);
        let fix = match &sbx {
            Some(sbx) => usage_sign_in_hint(sbx),
            None => format!(
                "check that `{program} -p hi --model haiku` works on this computer (signed in, \
                 and the haiku model served)"
            ),
        };
        anyhow!(
            "`{program} -p` printed no result while checking the usage window ({}); {fix}: {}",
            out.status,
            clip(said.trim())
        )
    })
}

/// How to sign in Claude Code in the sandbox, for a usage check: it has no item to answer.
fn usage_sign_in_hint(sbx: &crate::sandbox::Sbx) -> String {
    let hint = sbx.sign_in_hint();
    let head = hint.split(", then answer").next().unwrap_or(&hint);
    format!("{head}, then check again with `paja pool check-usage` (or Desk's Check usage now)")
}

/// The built-in tools an agent gets: reviewers read and run commands, builders also edit.
/// `--allowedTools` and the deny-list hook still decide what each call may do.
fn agent_tools(read_only: bool) -> &'static str {
    if read_only {
        "Read,Glob,Grep,Bash"
    } else {
        "Read,Edit,Write,Glob,Grep,Bash"
    }
}

/// A session stopped at its `--max-turns` limit. Carries Claude Code's result, which still
/// reports what the session spent and its session id.
#[derive(Debug)]
pub(super) struct TurnLimit(pub(super) Value);

impl std::fmt::Display for TurnLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Claude Code stopped at its turn limit")
    }
}

impl std::error::Error for TurnLimit {}

pub(super) fn turn_limit(err: &anyhow::Error) -> Option<&TurnLimit> {
    err.chain().find_map(|e| e.downcast_ref::<TurnLimit>())
}

/// The deny-list hook never ran during a session, so its work was not trusted and thrown away.
/// Its session is never resumed.
#[derive(Debug)]
pub(super) struct HookNeverRan(String);

impl std::fmt::Display for HookNeverRan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HookNeverRan {}

/// Claude Code ran and exited with an error or reported one: nothing Paja itself refused, so a
/// failed resume may be tried again as a fresh session. Holds the JSON result when Claude Code
/// printed one.
#[derive(Debug)]
pub(super) struct ClaudeFailed(pub(super) String, pub(super) Option<Value>);

impl std::fmt::Display for ClaudeFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ClaudeFailed {}

/// A step stopped at the usage or rate limit (`api_error_status` 429). Its work is kept and the
/// item resumes after the window resets.
#[derive(Debug, Clone)]
pub(super) struct UsageLimit {
    /// Claude Code's failed result, which still says what the step spent.
    pub(super) result: Option<Value>,
    /// Paja's error text for the failure: its prefix, then Claude Code's stdout and stderr (or
    /// the result's text). The round keeps it clipped, beside the result.
    pub(super) error: Option<String>,
    /// When the window resets, in milliseconds since the epoch, if Claude Code said so.
    pub(super) resets_at: Option<u64>,
    /// Not a stop Claude Code made: the recorded window was nearly used up, so the step was
    /// never started. Says which window, for the person.
    pub(super) nearly: Option<String>,
    /// With `nearly`: the window that holds is Claude Code's own `rejected` limit, which a
    /// changed usage-limit setting doesn't release.
    pub(super) nearly_rejected: bool,
}

/// The result Claude Code printed for the failure behind `err`, as Paja read it (the stream folded
/// into its final result), when there is one: kept with an `error` round, so a failure Paja
/// doesn't recognise, a usage limit in a new format included, can be read back from the log.
pub(super) fn claude_result(err: &anyhow::Error) -> Option<Value> {
    let ClaudeFailed(_, result) = err.chain().find_map(|e| e.downcast_ref::<ClaudeFailed>())?;
    result.clone()
}

/// The usage limit behind `err`, if that is what stopped the step.
pub(super) fn usage_limit(err: &anyhow::Error) -> Option<UsageLimit> {
    let ClaudeFailed(text, result) = err.chain().find_map(|e| e.downcast_ref::<ClaudeFailed>())?;
    let limited = match result {
        Some(out) => out["api_error_status"].as_u64() == Some(429),
        None => false,
    };
    limited.then(|| UsageLimit {
        resets_at: reset_time(result.as_ref(), text),
        error: Some(text.clone()),
        result: result.clone(),
        nearly: None,
        nearly_rejected: false,
    })
}

/// When the window resets, from Claude Code's result: a `resets_at` field (seconds or
/// milliseconds); else the `resetsAt` of the `rejected` window in its `rate_limit_info` (the
/// stream's last `rate_limit_event`, folded in by [`fold_stream`]), which is where Claude Code
/// says it today, while its text reads "You've hit your 5-hour limit · resets 3pm (UTC)"; else
/// the epoch seconds after the `|` in an older Claude Code's "usage limit reached|<seconds>"
/// text, in the result or the error text.
pub(super) fn reset_time(result: Option<&Value>, text: &str) -> Option<u64> {
    let as_ms = |n: u64| if n < 100_000_000_000 { n * 1000 } else { n };
    if let Some(n) = result.and_then(|r| r["resets_at"].as_u64()) {
        return Some(as_ms(n));
    }
    let rejected = result
        .map(|r| &r["rate_limit_info"])
        .filter(|info| info["status"] == "rejected")
        .and_then(|info| info["resetsAt"].as_u64());
    if let Some(n) = rejected {
        return Some(as_ms(n));
    }
    let from_text = |text: &str| {
        let (_, after) = text.rsplit_once('|')?;
        let digits: String = after
            .trim()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        // Ten digits or more: an epoch, not a stray number.
        (digits.len() >= 10)
            .then(|| digits.parse::<u64>().ok())
            .flatten()
    };
    result
        .and_then(|r| r["result"].as_str())
        .and_then(from_text)
        .or_else(|| from_text(text))
        .map(as_ms)
}

/// Why a failed `claude -p` result must not be retried as a fresh session, and what the person
/// does about it: a sign-in that no longer works fails a new session the same way. (A usage
/// limit does too, but it is not for the person: see [`usage_limit`].)
pub(super) fn not_retried(out: &Value) -> Option<&'static str> {
    match out["api_error_status"].as_u64() {
        Some(401 | 403) => Some(
            "Claude Code's sign-in was refused; run `claude` and sign in again (or check \
             ANTHROPIC_API_KEY), then answer the item to run it again",
        ),
        _ => None,
    }
}

/// The arguments of one headless Claude Code session (the prompt goes on stdin). Every agent
/// runs in auto mode, with or without a sandbox; `settings` (the deny-list hook) is given only
/// outside one.
fn claude_args(
    settings: Option<String>,
    harness: [String; 2],
    read_only: bool,
    model_args: &[String],
    tools: &[&str],
    schema: Option<&Value>,
) -> Vec<String> {
    // stream-json (which needs `--verbose`) carries the `rate_limit_event` messages the usage
    // window is read from; [`fold_stream`] turns the stream back into the one final result.
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-mode",
    ]
    .into_iter()
    .map(String::from)
    // Auto mode, Anthropic's own safety checks, as an extra layer beside the hook. Never
    // bypassPermissions (the sandbox image's default) and never a weaker mode.
    .chain(["auto".to_string()])
    // No settings files at all, only the deny-list hook: neither the owner's settings nor
    // a settings file on the branch can loosen or switch it off.
    .chain(["--setting-sources".to_string(), String::new()])
    .collect();
    if let Some(settings) = settings {
        args.extend(["--settings".to_string(), settings]);
    }
    // With no setting sources Claude Code loads no CLAUDE.md, so pass the harness from
    // main: the branch under review can't rewrite the rules its agents follow. It is empty for
    // the `paja init` agent ([`Harness::Omitted`]). One too long for the command line goes in
    // a file instead (`--append-system-prompt-file`, see [`fit_harness`]).
    args.extend(harness);
    // No MCP servers from anyone's configuration: agents get only Claude Code's own tools.
    args.push("--strict-mcp-config".to_string());
    // Only the built-in tools the role uses are defined at all, so no other tool (subagents,
    // web tools) reaches the agent or spends prompt tokens on its definition.
    args.extend(["--tools".to_string(), agent_tools(read_only).to_string()]);
    // Per-machine details (the worktree's path, its git status) go in the first message
    // instead of the system prompt, so sessions in different environments share a cached
    // prompt prefix.
    args.push("--exclude-dynamic-system-prompt-sections".to_string());
    // The model and effort come from `.paja/models` on main, so a change can't pick the models
    // that judge it.
    args.extend(model_args.iter().cloned());
    args.push("--allowedTools".to_string());
    args.extend(tools.iter().map(|t| t.to_string()));
    if let Some(schema) = schema {
        args.extend(["--json-schema".to_string(), schema.to_string()]);
    }
    args
}

/// The single result JSON of a `claude -p --output-format stream-json` run: the last message of
/// type `result`, with the latest `rate_limit_event`'s `rate_limit_info` added when the result
/// has none of its own. Output that is already one JSON value (an older Claude Code, a fake in
/// tests) is returned as it is, and so is output with no `result` message (a crash), so the
/// callers' errors still show what Claude Code printed.
pub(super) fn fold_stream(stdout: &[u8]) -> Vec<u8> {
    if serde_json::from_slice::<Value>(stdout).is_ok() {
        return stdout.to_vec();
    }
    let mut result: Option<Value> = None;
    let mut window: Option<Value> = None;
    for line in String::from_utf8_lossy(stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("result") => result = Some(message),
            Some("rate_limit_event") if message["rate_limit_info"].is_object() => {
                window = Some(message["rate_limit_info"].clone());
            }
            _ => {}
        }
    }
    let Some(mut result) = result else {
        return stdout.to_vec();
    };
    if let (Some(info), Some(map)) = (window, result.as_object_mut()) {
        map.entry("rate_limit_info").or_insert(info);
    }
    serde_json::to_vec(&result).unwrap_or_else(|_| stdout.to_vec())
}

thread_local! {
    // The step of an item's run this thread is in, for what its agents spend while they run.
    // `None` outside a run's scope; `Some(None)` in a scope before its first agent step.
    static LIVE: std::cell::RefCell<Option<Option<LiveStep>>> =
        const { std::cell::RefCell::new(None) };
}

/// While the returned guard lives, the agents this thread starts record what they spend as
/// they run ([`EV_USAGE_LIVE`]), for the step [`live_step`] last named. Outside such a scope
/// (a planner, a spec draft, a usage check) nothing is recorded, so an agent that belongs to
/// no item's step is never counted as one's.
#[must_use = "agents record their spend only while the guard lives"]
pub(super) fn live_scope() -> LiveScope {
    LiveScope {
        before: LIVE.with(|slot| slot.replace(Some(None))),
        _thread: std::marker::PhantomData,
    }
}

/// What [`live_scope`] returns; dropping it puts back the scope this thread was in before.
pub(super) struct LiveScope {
    before: Option<Option<LiveStep>>,
    // Not `Send`: dropped on another thread, it would set that thread's slot instead.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for LiveScope {
    fn drop(&mut self) {
        LIVE.with(|slot| *slot.borrow_mut() = self.before.take());
    }
}

/// Name the step the next agents of this thread's scope belong to, or none for an agent whose
/// spend no `run.round` records (the arbiter's goes in `run.arbitrated`): counted live, it would
/// drop out of the worker's figures once the next round is recorded. Outside a scope, nothing.
pub(super) fn live_step(step: Option<LiveStep>) {
    LIVE.with(|slot| {
        if let Some(current) = slot.borrow_mut().as_mut() {
            *current = step;
        }
    });
}

/// The step this thread's scope last named, if it is in one.
fn current_live_step() -> Option<LiveStep> {
    LIVE.with(|slot| slot.borrow().clone().flatten())
}

/// The raw stream-json one agent session printed, kept for its transcript (see
/// [`keep_streams`]), and the throwaway `PAJA_HOME` it ran with on the host, which the
/// transcript names instead of showing.
#[derive(Debug, Clone, Default)]
pub(super) struct KeptStream {
    pub(super) stdout: Vec<u8>,
    pub(super) scratch: Option<PathBuf>,
}

thread_local! {
    // `None` while no transcript is published; else every session this thread ran since the
    // last [`take_streams`], oldest first (a step can run more than one: a resume that failed
    // and a fresh session after it, say).
    static STREAM: std::cell::RefCell<Option<Vec<KeptStream>>> =
        const { std::cell::RefCell::new(None) };
}

/// While the returned guard lives, each agent session this thread runs keeps its raw stream for
/// [`take_streams`], besides the folded result every caller gets as before. Only a run whose
/// default branch publishes transcripts (`sessions = full`) asks for it.
#[must_use = "streams are kept only while the guard lives"]
pub(super) fn keep_streams() -> KeepStreams {
    KeepStreams {
        before: STREAM.with(|slot| slot.replace(Some(Vec::new()))),
        _thread: std::marker::PhantomData,
    }
}

/// What [`keep_streams`] returns; dropping it puts back what this thread kept before.
pub(super) struct KeepStreams {
    before: Option<Vec<KeptStream>>,
    // Not `Send`: dropped on another thread, it would set that thread's slot instead.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for KeepStreams {
    fn drop(&mut self) {
        STREAM.with(|slot| *slot.borrow_mut() = self.before.take());
    }
}

/// The streams of the sessions this thread ran since the last call, oldest first; empty when
/// streams aren't kept.
pub(super) fn take_streams() -> Vec<KeptStream> {
    STREAM.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    })
}

/// Keep `stdout` as another of this thread's streams, when streams are kept.
fn keep_stream(stdout: &[u8], scratch: Option<&Path>) {
    STREAM.with(|slot| {
        if let Some(kept) = slot.borrow_mut().as_mut() {
            kept.push(KeptStream {
                stdout: stdout.to_vec(),
                scratch: scratch.map(Path::to_path_buf),
            });
        }
    });
}

/// A host scratch directory (if any) that is removed when this is dropped.
struct Scratch(Option<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(dir) = &self.0 {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The most characters a `claude` command line may hold: well under Windows' 32,767, since
/// the harness (`CLAUDE.md`), the hook settings and the schema all travel on it.
const COMMAND_LINE_BUDGET: usize = 30_000;

/// Run headless Claude Code in the environment and return its JSON result. The programs it may
/// run besides local git are the ones `.paja/commands` on `base` lists.
pub(super) fn claude(home: &Home, env: &Env, base: &str, session: &Session) -> Result<Value> {
    claude_with(home, env, base, session, None, Harness::DefaultBranch)
}

/// How an agent session starts: what it is asked, the tools it may use without asking, the
/// schema its answer is held to (if any), whether it only reads, and its model's arguments.
#[derive(Clone, Copy)]
pub(super) struct Session<'a> {
    pub(super) prompt: &'a str,
    pub(super) tools: &'a [&'a str],
    pub(super) schema: Option<&'a Value>,
    pub(super) read_only: bool,
    pub(super) model_args: &'a [String],
}

/// Whether an agent's system prompt carries the default branch's `CLAUDE.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Harness {
    /// The rules of a repository Paja works in: every agent that builds or judges its work.
    DefaultBranch,
    /// Left out: for an agent that judges a repository Paja doesn't work in yet (`paja init`),
    /// whose `CLAUDE.md` is data to read, not rules.
    Omitted,
}

/// The length of `cmd`'s command line as Windows quotes it for an `.exe`, with the sandbox's
/// wrapping when there is one: at most each argument in quotes and a space, and a `\` before
/// every `"` or `\`. A `.cmd` or `.bat` goes through `cmd.exe`, which escapes differently.
fn command_line_length(cmd: &Command) -> usize {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|arg| {
            let arg = arg.to_string_lossy();
            arg.len() + 3 + arg.matches(['"', '\\']).count()
        })
        .sum()
}

/// The `claude` command for `harness`, the system-prompt text from the default branch's
/// `CLAUDE.md`: with `--append-system-prompt` when the whole command line fits Paja's budget,
/// else with `--append-system-prompt-file` and a file `write` makes of it (returning its path as
/// the command sees it), so a project's long `CLAUDE.md` still reaches the system prompt. A
/// command line over the budget even then is refused before anything starts.
fn fit_harness(
    harness: &str,
    write: impl FnOnce(&str) -> Result<String>,
    build: impl Fn([String; 2]) -> Result<Command>,
) -> Result<Command> {
    let mut cmd = build(["--append-system-prompt".to_string(), harness.to_string()])?;
    if command_line_length(&cmd) > COMMAND_LINE_BUDGET && !harness.is_empty() {
        cmd = build(["--append-system-prompt-file".to_string(), write(harness)?])?;
    }
    let line = command_line_length(&cmd);
    if line > COMMAND_LINE_BUDGET {
        let longest = cmd
            .get_args()
            .max_by_key(|arg| arg.len())
            .map(|arg| arg.to_string_lossy().into_owned())
            .unwrap_or_default();
        bail!(
            "the `claude` command line would be {line} characters, over Paja's budget of \
             {COMMAND_LINE_BUDGET} (Windows allows 32,767); its longest argument starts `{}`",
            longest.chars().take(60).collect::<String>()
        );
    }
    Ok(cmd)
}

/// A file removed when dropped: the harness file of one agent's session.
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// [`claude`], with `programs` (when given) as the programs the hook lets it run instead of
/// `.paja/commands`: for a repository that has no such file yet; and `harness`, whether the
/// default branch's `CLAUDE.md` goes in the system prompt.
#[expect(clippy::too_many_lines, reason = "split: command, session, trust")]
pub(super) fn claude_with(
    home: &Home,
    env: &Env,
    base: &str,
    session: &Session,
    programs: Option<&[String]>,
    harness: Harness,
) -> Result<Value> {
    let Session {
        prompt,
        tools,
        schema,
        read_only,
        model_args,
    } = *session;
    let program = claude_program();
    let harness = match (harness == Harness::DefaultBranch)
        .then(|| read_from_base(&env.path, base, "CLAUDE.md"))
        .transpose()?
        .flatten()
    {
        Some(text) => format!("The project's CLAUDE.md, as it is on the default branch:\n\n{text}"),
        None => String::new(),
    };
    let git_identity = git_identity(&env.path);
    let guard = GitGuard::new(&env.path)?;
    // Agents get a throwaway PAJA_HOME, so trying the CLI never touches the factory's state.
    // The sandbox keeps its own (`sandbox::SCRATCH`), so none is made on the host then. The guard
    // removes it on every way out, an early error included.
    let sbx = crate::sandbox::active();
    let scratch = Scratch(if sbx.is_none() {
        Some(tempfile_dir(&env.path)?)
    } else {
        None
    });
    // In the sandbox the deny-list hook (a host program) doesn't run; the sandbox is the guard.
    let (settings, stamp, exe) = if sbx.is_some() {
        (String::new(), PathBuf::new(), PathBuf::new())
    } else {
        // The programs the project allows, as main has them; a file that can't be read or
        // parsed stops the agent before it starts.
        let programs = match programs {
            Some(given) => Ok(given.to_vec()),
            None => read_from_base(&env.path, base, crate::hook::COMMANDS_FILE)
                .and_then(|text| crate::hook::Commands::parse(text.as_deref()))
                .map(|c| if read_only { c.reviewer } else { c.builder }),
        };
        programs.and_then(|programs| hook_settings(&env.path, home, read_only, &programs))?
    };
    // The prompt goes on stdin, not the command line: a review prompt holds the diff, and
    // Windows refuses a command line over 32,767 characters (os error 206).
    let build = |harness: [String; 2]| -> Result<Command> {
        let args = claude_args(
            (sbx.is_none()).then(|| settings.clone()),
            harness,
            read_only,
            model_args,
            tools,
            schema,
        );
        Ok(match &sbx {
            Some(sbx) => {
                let mut argv = vec![program.clone()];
                argv.extend(args);
                let argv = crate::sandbox::draining_stdin(&argv);
                let mut cmd = in_sandbox(sbx, &env.path, git_identity.clone(), Err(&argv))?;
                // `sbx exec` passes stdin through only when asked to, and the program it runs
                // reads all of it before the agent starts (see `draining_stdin`).
                crate::sandbox::keep_stdin(&mut cmd);
                cmd
            }
            None => {
                let mut cmd = crate::platform::command(&program);
                cmd.current_dir(&env.path);
                without_credentials(
                    &mut cmd,
                    scratch.0.as_deref().unwrap_or(&env.path),
                    git_identity.clone(),
                );
                cmd.args(&args);
                cmd
            }
        })
    };
    // A harness too long for the command line goes in a file in the worktree's git directory,
    // which the sandbox mounts too: out of the worktree, so it never shows in the change, and
    // made fresh for each session, so a session can't leave rules for the next. It is removed
    // when the session ends.
    let mut harness_file = RemoveOnDrop(None);
    let write = |text: &str| -> Result<String> {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = git(
            &env.path,
            &["rev-parse", "--path-format=absolute", "--git-dir"],
        )?;
        let file = PathBuf::from(dir).join(format!(
            "paja-harness-{}-{}-{}.md",
            std::process::id(),
            crate::events::now_ms(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        // Removed however the session ends, a failed write included; and made new, so a file
        // or link something planted at the name is refused rather than written through.
        harness_file.0 = Some(file.clone());
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .and_then(|mut out| std::io::Write::write_all(&mut out, text.as_bytes()))
            .with_context(|| {
                format!(
                    "writing the project's CLAUDE.md for the agent to {}; check that the \
                     repository's .git directory is writable",
                    file.display()
                )
            })?;
        match &sbx {
            Some(_) => crate::sandbox::in_sandbox_path(&file),
            None => Ok(file.to_string_lossy().into_owned()),
        }
    };
    let mut cmd = match fit_harness(&harness, write, build) {
        Ok(cmd) => cmd,
        Err(err) => {
            let _ = std::fs::remove_file(&stamp);
            if let Some(dir) = stamp.parent().filter(|_| sbx.is_none()) {
                let _ = std::fs::remove_dir(dir);
            }
            return Err(err);
        }
    };
    let before = git_head(&env.path);
    let status_before = git_status(&env.path);
    // Inside an item's step, what the session spends is recorded as it runs, so the person
    // sees it grow rather than only once the round ends.
    let live = current_live_step().map(|step| {
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let call = format!(
            "{}-{}-{}",
            std::process::id(),
            crate::events::now_ms(),
            CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        (step, call)
    });
    let mut tally = LiveTally::default();
    let mut shown = [0; 4];
    let mut watch = |bytes: &[u8], ended: bool| {
        let Some((step, call)) = &live else {
            return;
        };
        tally.feed(bytes);
        let counts = tally.counts();
        // Once the session ended, its final figures follow below.
        if counts != shown && !ended {
            // Only a figure to show: a write that fails doesn't stop the agent.
            let _ = record_live(home, step, call, counts, None, false);
            shown = counts;
        }
    };
    let output = crate::platform::output_until_stopped_watched(
        &mut cmd,
        Some(prompt.as_bytes().to_vec()),
        crate::platform::Watch {
            every: LIVE_EVERY,
            watch: &mut watch,
        },
    )
    .map(|mut out| {
        // Held until the git guard has passed (below): a session that changed git's
        // configuration leaves no stream for a transcript, whose publishing runs git.
        let raw = std::mem::take(&mut out.stdout);
        out.stdout = fold_stream(&raw);
        (out, raw)
    });
    let (output, raw) = match output {
        Ok((out, raw)) => (Ok(out), Some(raw)),
        Err(err) => (Err(err), None),
    };
    let scratch_path = scratch.0.clone();
    if let Some((step, call)) = &live {
        // The session's own totals once it ended, and its cost, unless it resumed one whose
        // result counts the earlier rounds too.
        let result = output
            .as_ref()
            .ok()
            .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
        let usage = result.as_ref().map(|r| &r["usage"]);
        let counts = match usage.filter(|u| u.is_object()) {
            Some(usage) => [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .map(|key| usage[key].as_u64().unwrap_or(0)),
            None => tally.counts(),
        };
        let resumed = model_args.iter().any(|arg| arg == "--resume");
        let cost = result
            .as_ref()
            .and_then(|r| r["total_cost_usd"].as_f64())
            .filter(|_| !resumed);
        let _ = record_live(home, step, call, counts, cost, true);
    }
    drop(scratch);
    let hooked = stamp.exists();
    let _ = std::fs::remove_file(&stamp);
    if let Some(dir) = stamp.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    guard.check("the agent")?;
    // The raw stream is kept beside the result only when a transcript is published; the result,
    // and all Mestari decides from it, is the same either way.
    if let Some(raw) = &raw {
        keep_stream(raw, scratch_path.as_deref());
    }
    // Code the agent ran could also have swapped the hook's copy during the session.
    let hooked = sbx.is_some() || hooked && hook_copy_intact(&exe);
    if let (Some(sbx), Ok(out)) = (&sbx, &output) {
        // Not a failed check or session: the person has to sign in, once.
        if crate::sandbox::signed_out(
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        ) {
            bail!("{}", sbx.sign_in_hint());
        }
    }
    // A session that took more than one turn, or changed the worktree, used tools, so the hook
    // must have run. If it didn't, something (such as an administrator's policy) switched it
    // off and nothing the agent did can be trusted: throw it away, so a later run can't resume
    // and land it.
    let turns = output
        .as_ref()
        .ok()
        .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
        .and_then(|value| value["num_turns"].as_u64())
        .unwrap_or(0);
    // The harness file is mounted where code in the sandbox, or a program an agent ran on the
    // host, could write: one that changed during the session may have given the agent other
    // rules, so nothing it said or did is trusted, a reviewer's verdict included. Only the file
    // as the session ends is seen: one swapped and put back meanwhile goes unnoticed, as with
    // the hook's copy.
    let harness_intact = harness_file.0.as_ref().is_none_or(|file| {
        std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file())
            && std::fs::read(file).is_ok_and(|bytes| bytes == harness.as_bytes())
    });
    let untrusted = !harness_intact
        || !hooked
            && output.is_ok()
            && (turns > 1 || changed_since(&env.path, before.as_deref(), status_before.as_deref()));
    if untrusted {
        let fate = match before.as_deref() {
            Some(before) => match discard(env, before) {
                Ok(()) => "was discarded".to_string(),
                Err(err) => format!(
                    "could not be discarded ({err:#}); delete the branch {} before running it again",
                    env.branch
                ),
            },
            None => format!(
                "is still on the branch {} (its starting commit was unknown); check or delete it \
                 before running it again",
                env.branch
            ),
        };
        if !harness_intact {
            return Err(HookNeverRan(format!(
                "the project's CLAUDE.md that Paja gave the agent in {} was changed or replaced \
                 when its run in {} ended, so its work is not trusted and {fate}; check what writes \
                 to the repository's .git directory while agents run (the item's build or \
                 tests, a process left running), then run again",
                harness_file.0.as_deref().unwrap_or(Path::new("")).display(),
                env.path.display()
            ))
            .into());
        }
        return Err(HookNeverRan(format!(
            "Claude Code never called Paja's deny-list hook during the agent's run in {}, or the \
             hook's copy {} changed during it, so its work is not trusted and {fate}; check for \
             settings that disable hooks (such as `disableAllHooks` in managed settings) and run \
             again",
            env.path.display(),
            exe.display()
        ))
        .into());
    }
    let output = output.with_context(|| {
        format!(
            "running `{program}` (install Claude Code and sign in{})",
            crate::platform::CLAUDE_HINT
        )
    })?;
    // Checked before the exit status: a session at its turn limit exits with an error.
    if let Ok(value) = serde_json::from_slice::<Value>(&output.stdout) {
        if value["subtype"] == "error_max_turns" {
            return Err(TurnLimit(value).into());
        }
    }
    if !output.status.success() {
        // A Claude Code without headless auto mode rejects the flag: stop, never fall back to
        // another permission mode.
        if rejects_auto_mode(&output.stderr) {
            let text = tail(&output);
            bail!(
                "`{program} -p` does not accept `--permission-mode auto`; Paja always runs agents \
                 in auto mode and never falls back to another mode, so update Claude Code to a \
                 version that supports auto mode headless. Claude Code said: {text}"
            );
        }
        return Err(ClaudeFailed(
            format!(
                "`{program} -p` failed in {}: {}",
                env.path.display(),
                tail(&output)
            ),
            serde_json::from_slice(&output.stdout).ok(),
        )
        .into());
    }
    let value: Value = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("`{program} -p` printed something that is not JSON"))?;
    if value.get("is_error") == Some(&Value::Bool(true)) {
        return Err(ClaudeFailed(
            format!("`{program} -p` reported an error: {}", value["result"]),
            Some(value),
        )
        .into());
    }
    Ok(value)
}

/// Whether a failed run is Claude Code's command line rejecting `--permission-mode`. Only stderr
/// counts, and only a line that names the flag and says it is unknown or invalid: a session's
/// own JSON on stdout may mention the flag without the CLI having rejected it.
fn rejects_auto_mode(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::to_lowercase)
        .any(|line| {
            line.contains("--permission-mode")
                && [
                    "unknown option",
                    "invalid",
                    "allowed choices",
                    "unrecognized",
                ]
                .iter()
                .any(|word| line.contains(word))
        })
}

/// The owner's commit name and email, and their global ignore file, which agents' git uses
/// while git's global configuration is hidden from them.
pub(super) fn git_identity(repo: &Path) -> Vec<(&'static str, String)> {
    let config = |args: &[&str]| {
        let out = git_command()
            .arg("-C")
            .arg(repo)
            .arg("config")
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // The name and email from one git: `<key>\n<value>\0` for each entry, and the last one
    // of a key is the value git uses, as `git config <key>` answers.
    let (mut name, mut email) = (None, None);
    let listed = config(&["--null", "--get-regexp", r"^user\.(name|email)$"]).unwrap_or_default();
    for entry in listed.split('\0') {
        let value = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
        // A key with no `=` at all reads as empty, as `git config <key>` prints it.
        match entry.split_once('\n').unwrap_or((entry, "")) {
            ("user.name", v) => name = value(v),
            ("user.email", v) => email = value(v),
            _ => {}
        }
    }
    let mut vars = Vec::new();
    if let Some(name) = name {
        vars.push(("GIT_AUTHOR_NAME", name.clone()));
        vars.push(("GIT_COMMITTER_NAME", name));
    }
    if let Some(email) = email {
        vars.push(("GIT_AUTHOR_EMAIL", email.clone()));
        vars.push(("GIT_COMMITTER_EMAIL", email));
    }
    // Without it, editor and system files the owner ignores everywhere would be committed.
    // This is the second of the config entries `without_credentials` sets; when there is no
    // ignore file, it repeats the first, so git's own default ignore file still applies.
    let excludes = config(&["--path", "core.excludesFile"])
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let (key, value) = match excludes {
        Some(file) => ("core.excludesFile", file),
        None => ("credential.helper", String::new()),
    };
    vars.push(("GIT_CONFIG_KEY_1", key.into()));
    vars.push(("GIT_CONFIG_VALUE_1", value));
    vars
}

fn git_head(repo: &Path) -> Option<String> {
    let out = git_command()
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the worktree's HEAD or its uncommitted changes differ from before the run.
fn changed_since(repo: &Path, head: Option<&str>, status: Option<&str>) -> bool {
    git_head(repo).as_deref() != head || git_status(repo).as_deref() != status
}

/// `git status --porcelain`, to compare the worktree before and after an agent's run.
fn git_status(repo: &Path) -> Option<String> {
    let out = git_command()
        .arg("-C")
        .arg(repo)
        .args(["status", "--porcelain"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether a `git ls-files -v` listing marks any file assume-unchanged (a lowercase tag) or
/// skip-worktree (`S`).
pub(super) fn has_index_flags(listing: &str) -> bool {
    listing
        .lines()
        .any(|line| line.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S'))
}

/// The paths a `git ls-files -v` listing taken `before` the index was rebuilt shows hidden that
/// the rebuilt index (`after`) doesn't put back: marked assume-unchanged (a lowercase tag; the
/// owner's `core.ignoreStat` puts it back on every file) or skip-worktree (`S`; sparse checkout
/// puts it back outside the cone). Edits behind those flags were dropped by the rebuild.
pub(super) fn hidden_by_flags(before: &str, after: &str) -> Vec<String> {
    let tags = |listing: &str| -> std::collections::HashMap<String, char> {
        listing
            .lines()
            .filter_map(|line| {
                let mut chars = line.chars();
                let tag = chars.next()?;
                Some((chars.as_str().strip_prefix(' ')?.to_string(), tag))
            })
            .collect()
    };
    let now = tags(after);
    let mut hidden: Vec<String> = tags(before)
        .into_iter()
        .filter(|(path, tag)| {
            (tag.is_ascii_lowercase() || *tag == 'S') && now.get(path) != Some(tag)
        })
        .map(|(path, _)| path)
        .collect();
    hidden.sort();
    hidden
}

/// The paths among `changed` that a `git ls-files -v` listing marks skip-worktree: in a sparse
/// checkout, the files outside its cone, which Vasara's checks never build or run.
pub(super) fn outside_the_cone(listing: &str, changed: &str) -> Vec<String> {
    let skipped: std::collections::HashSet<&str> = listing
        .lines()
        .filter_map(|line| line.strip_prefix("S "))
        .collect();
    changed
        .lines()
        .filter(|path| skipped.contains(path))
        .map(str::to_string)
        .collect()
}

/// Put the environment's branch, index and files back at `to` after code ran there. The
/// index is rebuilt from scratch, so no file stays hidden behind an assume-unchanged flag,
/// and only sparse checkout's own skip-worktree flags come back. In a sparse checkout, a file
/// written at a tracked path outside the cone is put back and then removed again, as sparse
/// checkout has it. Ignored files such as `target/` stay.
pub(super) fn put_back(env: &Env, to: &str) -> Result<()> {
    let index = git(&env.path, &["rev-parse", "--git-path", "index"])?;
    let index = env.path.join(index);
    match std::fs::remove_file(&index) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(err).with_context(|| format!("removing git's index {}", index.display()))
        }
    }
    git(
        &env.path,
        &["checkout", "-q", "-f", "-B", env.branch.as_str(), to],
    )?;
    restore_sparse(env, to)?;
    git(&env.path, &["clean", "-q", "-f", "-d"])?;
    Ok(())
}

/// In a sparse checkout, a file present at a path outside the cone loses its skip-worktree
/// flag, and a forced checkout leaves its content as it is: write it back as committed at `to`,
/// then let sparse checkout remove it. Nothing in any other checkout.
fn restore_sparse(env: &Env, to: &str) -> Result<()> {
    if git(&env.path, &["config", "--bool", "core.sparseCheckout"]).is_ok_and(|v| v == "true") {
        git(&env.path, &["reset", "-q", "--hard", to])?;
        git(&env.path, &["sparse-checkout", "reapply"])?;
    }
    Ok(())
}

/// Put the environment's own branch back at `to` and drop every file made since, ignored
/// ones included, even if the agent switched branches.
pub(super) fn discard(env: &Env, to: &str) -> Result<()> {
    // Through `git()`, whose output is captured: `paja mcp`'s stdout is the MCP protocol, and
    // an error then says what git said.
    git(
        &env.path,
        &["checkout", "-q", "-f", "-B", env.branch.as_str(), to],
    )?;
    restore_sparse(env, to)?;
    git(&env.path, &["clean", "-q", "-f", "-d", "-x"])?;
    Ok(())
}

/// Keeps stamp directory names unique within one process.
static STAMPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Claude Code settings that run every tool call through `paja hook`, bounded to `root`.
/// Before handing them out, check that the hook really blocks a push and allows `git status`; an
/// agent never starts under a hook that doesn't.
pub(super) fn hook_settings(
    root: &Path,
    home: &Home,
    read_only: bool,
    programs: &[String],
) -> Result<(String, PathBuf, PathBuf)> {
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
    let command = match hook_command(&exe, root, home.root(), &stamp, read_only, programs) {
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
            self_test_hook(&swapped, root, read_only)
        });
    let _ = std::fs::remove_file(&trial);
    if let Err(err) = tested {
        let _ = std::fs::remove_dir(&private);
        return Err(err);
    }
    // Claude Code's timeout also counts as "allow", so leave the hook's own deadline room.
    let timeout = crate::hook::HOOK_DEADLINE_SECS * 3;
    let settings = json!({
        "hooks": {
            "PreToolUse": [{
                "matcher": "*",
                "hooks": [{"type": "command", "command": command, "timeout": timeout}]
            }]
        }
    })
    .to_string();
    Ok((settings, stamp, exe))
}

/// The shell command Claude Code runs for every tool call. It only blocks on exit 2, so a
/// hook that can't start (127), is killed or fails in any other way must block too.
fn hook_command(
    exe: &Path,
    root: &Path,
    home: &Path,
    stamp: &Path,
    read_only: bool,
    programs: &[String],
) -> Result<String> {
    Ok(format!(
        "{} hook --root {} --home {} --stamp {}{} --programs {} || exit 2",
        crate::platform::quote_hook_word(exe)?,
        crate::platform::quote_hook_word(root)?,
        crate::platform::quote_hook_word(home)?,
        crate::platform::quote_hook_word(stamp)?,
        if read_only { " --read-only" } else { "" },
        crate::platform::quote_hook_word(Path::new(&crate::hook::encode_programs(programs)))?
    ))
}

/// Run the hook `command` through the shell, as Claude Code does, and check that it blocks a
/// push (a commit when `read_only`) and allows a build.
fn self_test_hook(command: &str, root: &Path, read_only: bool) -> Result<()> {
    let (blocked, build) = crate::hook::self_test_inputs(root, read_only);
    let (code, stderr) = run_hook_once(command, &blocked)?;
    let blocks = code == Some(2) && stderr.contains("Blocked by Paja's deny-list");
    let (code, _) = run_hook_once(command, &build)?;
    if !blocks || code != Some(0) {
        bail!(
            "the deny-list hook command `{command}` failed its self-test (it must block `{}` \
             and allow `git status`), so no agent will start; rebuild paja from main, and \
             check that every path in the command exists as written",
            if read_only { "git commit" } else { "git push" }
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

/// This paja's own bytes, read once per process: what the hook copy must match, whatever later
/// happens to the file.
static RUNNING: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// [`RUNNING`]'s digest, which names the hook's copy.
static DIGEST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// Whether the hook's copy still matches this paja byte for byte.
fn hook_copy_intact(exe: &Path) -> bool {
    RUNNING
        .get()
        .is_some_and(|bytes| read_regular(exe).as_deref() == Some(bytes.as_slice()))
}

/// A git configuration file's entries as git itself reads them, leaving out `branch.*`:
/// ordinary git work (`push -u`, `checkout -b`) writes those, and they run no program. `None`
/// when git can't parse the file, which is then compared byte for byte. Includes are watched
/// as files of their own, so they aren't followed here. Git reads the file's `bytes` on stdin, so
/// what it parses is exactly these bytes and not whatever the file holds a moment later.
pub(super) fn config_entries(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write as _;
    let mut child = crate::platform::command("git")
        .args(["config", "--file", "-", "--no-includes", "--list", "--null"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // Written on its own thread, so a large file can't stall against git's output.
    let mut stdin = child.stdin.take()?;
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().ok()?;
    let written = writer.join().ok()?.is_ok();
    if !(written && out.status.success()) {
        return None;
    }
    let mut kept = Vec::new();
    for entry in out.stdout.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        if !entry.to_ascii_lowercase().starts_with(b"branch.") {
            kept.extend_from_slice(entry);
            kept.push(0);
        }
    }
    Some(kept)
}

/// What [`GitGuard`] keeps, in front of the raw bytes, for a configuration file git can't parse.
const UNPARSED: &[u8] = b"\0unparsed\0";

/// What [`GitGuard`] keeps for a configuration file whose bytes are `bytes`: its
/// [`config_entries`], or the bytes behind [`UNPARSED`]. Asked of git again only when the file's
/// bytes differ from the last time it was read in this process: git parses exactly those bytes
/// ([`config_entries`], with no includes), so the same bytes list the same entries, and every
/// check before and after each agent would otherwise start a git per file.
fn parsed_config(path: &Path, bytes: Vec<u8>) -> Vec<u8> {
    type Seen = std::collections::HashMap<PathBuf, (Vec<u8>, Vec<u8>)>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let seen = || {
        SEEN.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some((was, entries)) = seen().as_ref().and_then(|seen| seen.get(path)) {
        if *was == bytes {
            return entries.clone();
        }
    }
    // Parsed without the lock held, so other guards in this process don't wait on this git.
    let entries = config_entries(&bytes).unwrap_or_else(|| [UNPARSED, bytes.as_slice()].concat());
    seen()
        .get_or_insert_with(Seen::new)
        .insert(path.to_path_buf(), (bytes, entries.clone()));
    entries
}

/// The entries that differ between two [`config_entries`] listings, as `name: old -> new`,
/// `name added (value)` or `name removed`. Values show only in sections that hold no URLs or
/// credentials (`core.`, `extensions.` and the like), never when they look like a URL with a user
/// or a header, and are cut when long; a name with a URL in it shows only its section and key.
#[expect(clippy::too_many_lines, reason = "move nested `entries`, `shown` out")]
fn config_changes(before: &[u8], after: &[u8]) -> Vec<String> {
    if before.starts_with(UNPARSED) || after.starts_with(UNPARSED) {
        return Vec::new();
    }
    fn entries(raw: &[u8]) -> Vec<(String, String)> {
        raw.split(|b| *b == 0)
            .filter(|e| !e.is_empty())
            .map(|e| {
                let e = String::from_utf8_lossy(e);
                let (name, value) = e.split_once('\n').unwrap_or((&e, ""));
                (name.to_string(), value.to_string())
            })
            .collect()
    }
    // Only sections whose values carry no URLs or secrets show them; anything that looks like
    // a URL with a user, or a header, stays hidden even there.
    fn shown(name: &str, value: &str) -> String {
        let lower = name.to_ascii_lowercase();
        // Shown only for settings known to hold plain flags and numbers: a command line can
        // carry a secret with no marker at all (`sshpass -p x ssh`), and a path a local user
        // name (`core.hooksPath`, `safe.directory`, `init.templateDir`).
        const SHOWN: &[&str] = &[
            "core.repositoryformatversion",
            "core.bare",
            "core.filemode",
            "core.logallrefupdates",
            "core.ignorecase",
            "core.precomposeunicode",
            "core.symlinks",
            "core.autocrlf",
            "core.eol",
            "core.safecrlf",
            "core.abbrev",
            "core.quotepath",
            "core.sparsecheckout",
            "core.sparsecheckoutcone",
            "core.untrackedcache",
            "core.splitindex",
            "core.compression",
            "core.checkstat",
            "core.trustctime",
            "core.preloadindex",
            "core.fscache",
            "core.longpaths",
            "core.commitgraph",
            "core.multipackindex",
            "init.defaultbranch",
        ];
        let plain = SHOWN.contains(&lower.as_str())
            || ["extensions.", "gc.", "index.", "feature."]
                .iter()
                .any(|prefix| lower.starts_with(prefix))
                && !lower[..lower.rfind('.').unwrap_or(0)].contains('.')
                && ![
                    "password",
                    "token",
                    "secret",
                    "key",
                    "credential",
                    "header",
                    "command",
                    "path",
                    "dir",
                ]
                .iter()
                .any(|word| lower.contains(word));
        let value_lower = value.to_ascii_lowercase();
        let risky = [
            "@",
            "://",
            "authorization",
            "bearer",
            "ghp_",
            "ghs_",
            "github_pat_",
        ]
        .iter()
        .any(|bit| value_lower.contains(bit));
        if !plain || risky {
            return "(value hidden)".into();
        }
        let mut cut: String = value
            .chars()
            .take(80)
            .collect::<String>()
            .replace('\n', "\\n")
            // A backtick would end the code span the value is shown in, and a backslash
            // doesn't escape one there.
            .replace('`', "'");
        if value.chars().count() > 80 {
            cut.push('…');
        }
        format!("`{cut}`")
    }
    // A subsection can hold a URL with a user and password (`url.<url>.insteadof`), a local
    // path (`includeIf.gitdir:/home/<user>/...`) or a token with no marker at all, so it shows
    // only in the sections whose values show.
    fn shown_name(name: &str) -> String {
        let first = name.split('.').next().unwrap_or("");
        let last = name.rsplit('.').next().unwrap_or("");
        let has_subsection = name.len() > first.len() + last.len() + 1;
        // The sections whose values `shown` may show by prefix; git uses no subsections in
        // `core`, `safe` or `init`, so one there is hand-written and could hold anything.
        let plain = ["extensions", "gc", "index", "feature"]
            .iter()
            .any(|section| first.eq_ignore_ascii_case(section));
        if has_subsection && (!plain || name.contains('@') || name.contains("://")) {
            format!("{first}.(hidden).{last}")
        } else {
            name.to_string()
        }
    }
    let (was, now) = (entries(before), entries(after));
    let mut changes = Vec::new();
    let names: std::collections::BTreeSet<&str> = was
        .iter()
        .chain(&now)
        .map(|(name, _)| name.as_str())
        .collect();
    for name in names {
        let old: Vec<&str> = was
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect();
        let new: Vec<&str> = now
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect();
        if old == new {
            continue;
        }
        let list = |values: &[&str]| -> String {
            values
                .iter()
                .map(|v| shown(name, v))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let shown_as = shown_name(name);
        let name = shown_as.as_str();
        changes.push(match (old.is_empty(), new.is_empty()) {
            (true, _) => format!("{name} added ({})", list(&new)),
            (_, true) => format!("{name} removed"),
            _ => format!("{name}: {} -> {}", list(&old), list(&new)),
        });
    }
    // A rewritten config would make a very long error and event.
    if changes.len() > MAX_CHANGES_SHOWN {
        let more = changes.len() - MAX_CHANGES_SHOWN;
        changes.truncate(MAX_CHANGES_SHOWN);
        changes.push(format!("and {more} more"));
    }
    changes
}

/// How many changed config entries a tamper stop names before it says "and N more".
const MAX_CHANGES_SHOWN: usize = 20;

/// A file's contents, read only when it is a plain file: opening a FIFO someone planted
/// would hang. Anything else reads as a marker that differs from every real content.
fn read_regular(path: &Path) -> Option<Vec<u8>> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => std::fs::read(path).ok(),
        Ok(_) => Some(b"\0not a regular file\0".to_vec()),
        Err(_) => None,
    }
}

/// The paja binary the hook runs from: a copy in the factory home, so an agent's own
/// `cargo build` can't replace the binary that judges it. Made once per `paja run` from the
/// binary that is running (on Linux even if the file on disk has been rebuilt since; elsewhere
/// it is the file on disk when the run first needs it); copies other runs
/// left behind are removed once they are a day old.
fn hook_binary(home: &Home) -> Result<PathBuf> {
    let _lock = home.lock()?;
    let dir = home.root().join("hook");
    // Nobody else may swap the hook's binary: the directory is this user's alone.
    crate::platform::ensure_private_dir(&dir).with_context(|| {
        format!(
            "making {} private to this user for the deny-list hook",
            dir.display()
        )
    })?;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > day);
            if stale {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let running =
        crate::platform::running_exe().context("finding the paja binary for the deny-list hook")?;
    let bytes = match RUNNING.get() {
        Some(bytes) => bytes,
        None => {
            let read = std::fs::read(&running)
                .with_context(|| format!("reading {} for the deny-list hook", running.display()))?;
            RUNNING.get_or_init(|| read)
        }
    };
    // One copy per build of paja, shared by every run of it, so copies don't pile up. Hashed
    // once per process: over a debug binary's 100 MB the hash takes a fifth of a second, which
    // every agent paid before.
    let digest = *DIGEST.get_or_init(|| {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        })
    });
    // `.exe` on Windows, which runs nothing without it.
    let exe = dir.join(format!(
        "paja-{}-{digest:016x}{}",
        bytes.len(),
        std::env::consts::EXE_SUFFIX
    ));
    // The copy sits in the factory home, which code an agent runs could reach. Use it only
    // while it still matches this paja byte for byte; otherwise copy again.
    if !hook_copy_intact(&exe) {
        // Write under a temporary name and rename, so no run ever sees half a binary.
        let partial = dir.join(format!(
            "partial-{}-{}",
            std::process::id(),
            crate::events::now_ms()
        ));
        let written = (|| {
            let mut file = crate::platform::create_private_file(&partial)?;
            std::io::Write::write_all(&mut file, bytes)?;
            drop(file);
            std::fs::rename(&partial, &exe)
        })();
        written
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&partial);
            })
            .with_context(|| {
                format!(
                    "copying {} to {} for the deny-list hook; check that {} is writable",
                    running.display(),
                    exe.display(),
                    dir.display()
                )
            })?;
    }
    // Keep the copy fresh so another run's cleanup leaves it alone.
    crate::platform::touch(&exe);
    Ok(exe)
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

pub(super) fn tempfile_dir(near: &Path) -> Result<PathBuf> {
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
pub(super) fn without_credentials(
    cmd: &mut Command,
    scratch: &Path,
    git_identity: Vec<(&str, String)>,
) {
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
        .env_remove(crate::sandbox::PASSED_VAR)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_ENTERPRISE_TOKEN")
        .env_remove("GITHUB_ENTERPRISE_TOKEN")
        .env_remove("PAJA_GH")
        .env_remove("SSH_AUTH_SOCK")
        .env_remove("CARGO_REGISTRY_TOKEN")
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
}

/// A snapshot of the git configuration, hooks and attributes a worktree's git reads, all of
/// them outside the worktree and shared with the repository. Code that an agent, Vasara's
/// checks or a reviewer's build runs could change them to make Mestari's own git run a program
/// with Mestari's credentials (a credential helper, a filter). Mestari takes the snapshot before
/// such code runs and checks it before it runs git there again.
pub(super) struct GitGuard {
    files: Vec<PathBuf>,
    /// Watched files that are not git configuration, compared byte for byte.
    raw: Vec<PathBuf>,
    hooks: Vec<PathBuf>,
    snapshot: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// Every other worktree's links and configuration: code here could repoint another
    /// environment's git. Those come and go as other runs work, so only a file that still
    /// exists and now differs counts.
    others: Vec<PathBuf>,
    others_snapshot: Vec<Option<Vec<u8>>>,
}

/// How deep [`GitGuard`] follows includes inside included files; git stops at 10.
const MAX_INCLUDE_DEPTH: usize = 10;

/// Every file the `include.path` and `includeIf.*.path` entries of the config file `file` name,
/// conditions or not, resolved against `file`'s directory as git does. An entry git can't expand
/// (`~nosuchuser/x`) fails rather than leaving its file unwatched.
fn includes_in(file: &Path) -> Result<Vec<PathBuf>> {
    let listed = git_command()
        .args(["config", "--file"])
        .arg(file)
        .args([
            "--path",
            "--null",
            "--get-regexp",
            r"^include(if\..*)?\.path$",
        ])
        .output()
        .context("running git config to list includes (is git installed?)")?;
    let none = listed.status.code() == Some(1) && listed.stderr.is_empty();
    if !listed.status.success() && !none {
        bail!(
            "listing the includes in {} failed: {}; fix the include.path or includeIf.*.path \
             entry it names, then run again",
            file.display(),
            String::from_utf8_lossy(&listed.stderr).trim()
        );
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    Ok(String::from_utf8_lossy(&listed.stdout)
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .map(|(_, path)| {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                dir.join(path)
            }
        })
        .collect())
}

/// What the owner's git configuration sets, as git run in one directory reads it: the last
/// `core.hooksPath` and `core.attributesFile` (the values git uses), and every
/// `include.path` and `includeIf.*.path` entry with the origin that names it.
struct OwnerConfig {
    hooks_path: Option<String>,
    attributes_file: Option<String>,
    /// (origin, path): only includes read from a file, since one from the command line or the
    /// environment names no file whose directory a relative path is read against.
    includes: Vec<(String, String)>,
}

/// [`OwnerConfig`] for `base`, from one `git config` there. Asked without Paja's own
/// overrides, which would answer `/dev/null` for `core.hooksPath`: gh runs git without them.
/// Reading the configuration runs no hook. Exit 1 with nothing on stderr is nothing set at
/// all; any other failure (a value `--path` can't expand, which git itself would refuse too)
/// fails closed rather than watching none of them.
fn owner_config(base: &Path) -> Result<OwnerConfig> {
    // Not `git_command()`, whose `-c` overrides would show up here, but run the same way:
    // in its own process group, so Ctrl-C stops the run between steps rather than failing
    // this git, and never prompting.
    let mut cmd = crate::platform::command("git");
    crate::platform::own_process_group(&mut cmd);
    let listed = cmd
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .arg("-C")
        .arg(base)
        .args([
            "config",
            "--path",
            "--null",
            "--show-origin",
            "--get-regexp",
            r"^(include(if\..*)?\.path|core\.hookspath|core\.attributesfile)$",
        ])
        .output()
        .context("running git config to read the owner's configuration (is git installed?)")?;
    let none = listed.status.code() == Some(1) && listed.stderr.is_empty();
    if !listed.status.success() && !none {
        bail!(
            "reading git's configuration in {} failed: {}; fix the include.path, \
             includeIf.*.path, core.hooksPath or core.attributesFile entry it names, then run \
             again",
            base.display(),
            String::from_utf8_lossy(&listed.stderr).trim()
        );
    }
    let mut config = OwnerConfig {
        hooks_path: None,
        attributes_file: None,
        includes: Vec::new(),
    };
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    // `<origin>\0<key>\n<value>\0` for each entry, in the order git reads them.
    let mut fields = listed.split('\0');
    while let (Some(origin), Some(entry)) = (fields.next(), fields.next()) {
        let Some((key, value)) = entry.split_once('\n') else {
            continue;
        };
        match key {
            "core.hookspath" => config.hooks_path = Some(value.trim().to_string()),
            "core.attributesfile" => config.attributes_file = Some(value.trim().to_string()),
            _ => {
                if let Some(origin) = origin.strip_prefix("file:") {
                    config
                        .includes
                        .push((origin.to_string(), value.to_string()));
                }
            }
        }
    }
    Ok(config)
}

impl GitGuard {
    #[expect(clippy::too_many_lines, reason = "split: dirs, hooks, config files")]
    #[expect(clippy::cognitive_complexity, reason = "dirs, hooks, config files")]
    pub(super) fn new(worktree: &Path) -> Result<GitGuard> {
        // Both directories from one git: `--absolute-git-dir`, then `--git-common-dir`.
        let dirs = git(
            worktree,
            &["rev-parse", "--absolute-git-dir", "--git-common-dir"],
        )?;
        let dirs: Vec<PathBuf> = dirs
            .lines()
            .map(|line| {
                let path = PathBuf::from(line);
                if path.is_absolute() {
                    path
                } else {
                    worktree.join(path)
                }
            })
            .collect();
        let [own, common] = <[PathBuf; 2]>::try_from(dirs).map_err(|dirs| {
            anyhow::anyhow!(
                "git rev-parse --absolute-git-dir --git-common-dir in {} printed {} lines, not 2; \
                 move the repository to a path without line breaks and run again",
                worktree.display(),
                dirs.len()
            )
        })?;
        // The repository's hooks, and wherever the owner's `core.hooksPath` points: gh runs
        // git without Paja's overrides.
        let mut hooks = vec![common.join("hooks")];
        // A relative path in the configuration is relative to where git runs: gh runs it in the
        // main checkout, next to the shared git directory, not in this worktree.
        let main_checkout = common.parent().unwrap_or(&common).to_path_buf();
        // The owner's `core.hooksPath` and `core.attributesFile`, and every include, from one
        // git in the worktree and one in the main checkout (see [`owner_config`]): a
        // conditional include active in only one of them can set a value or pull in a file
        // there alone.
        let owner = [worktree, main_checkout.as_path()]
            .into_iter()
            .map(owner_config)
            .collect::<Result<Vec<_>>>()?;
        let owner_setting = |key: fn(&OwnerConfig) -> &Option<String>| -> Vec<String> {
            let mut values = Vec::new();
            for value in owner.iter().filter_map(|config| key(config).clone()) {
                if !value.is_empty() && !values.contains(&value) {
                    values.push(value);
                }
            }
            values
        };
        for owner_hooks in owner_setting(|config| &config.hooks_path) {
            hooks.push(main_checkout.join(owner_hooks));
        }
        // The owner's global configuration, which Mestari's own git reads.
        let home = crate::platform::home_dir();
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")));
        let global: Vec<PathBuf> = home
            .iter()
            .map(|h| h.join(".gitconfig"))
            .chain(
                xdg.iter()
                    .flat_map(|x| [x.join("git/config"), x.join("git/attributes")]),
            )
            .chain(std::env::var_os("GIT_CONFIG_GLOBAL").map(PathBuf::from))
            .collect();
        let mut guard = GitGuard {
            // The worktree's links to the repository too: rewriting them would point git at
            // another configuration without touching these files.
            files: vec![
                common.join("config"),
                common.join("config.worktree"),
                own.join("config.worktree"),
                common.join("info/attributes"),
                common.join("info/grafts"),
                worktree.join(".git"),
                own.join("commondir"),
                own.join("gitdir"),
                common.join("info/exclude"),
                // Sparse checkout's patterns decide which files may be skip-worktree; new
                // ones could hide a test from the checks.
                own.join("info/sparse-checkout"),
            ],
            raw: Vec::new(),
            hooks,
            snapshot: Vec::new(),
            others: Vec::new(),
            others_snapshot: Vec::new(),
        };
        guard.files.extend(global);
        guard.raw = guard
            .files
            .iter()
            .filter(|path| {
                !(path.ends_with("config")
                    || path.ends_with("config.worktree")
                    || path.ends_with(".gitconfig"))
            })
            .cloned()
            .collect();
        // Every file git reads configuration from here, includes and the system file among
        // them, and every file an include names, read or not: one that doesn't exist yet
        // could be created.
        // Listed from the worktree, where Mestari's git runs, and from the main checkout, where
        // gh runs git: a conditional include (`includeIf.onbranch:`, `gitdir:`) can be active in
        // only one of them, and so can the includes inside the file it pulls in.
        for base in [worktree, main_checkout.as_path()] {
            let origins = git(base, &["config", "--list", "--show-origin", "--name-only"])?;
            for line in origins.lines() {
                if let Some(file) = line
                    .strip_prefix("file:")
                    .and_then(|l| l.split('\t').next())
                {
                    let path = Path::new(file);
                    let path = if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        base.join(path)
                    };
                    if !guard.files.contains(&path) {
                        guard.files.push(path);
                    }
                }
            }
        }
        // Each include with the file that names it: git reads a relative include against that
        // file's directory, whichever directory git runs in, so Mestari's git in the worktree
        // and gh's in the main checkout read the same files. A relative origin is relative to
        // where that git runs.
        let mut included = Vec::new();
        for (base, config) in [worktree, main_checkout.as_path()].into_iter().zip(&owner) {
            for (origin, file) in &config.includes {
                let path = PathBuf::from(file);
                let path = if path.is_absolute() {
                    path
                } else {
                    let origin = base.join(origin);
                    origin.parent().unwrap_or(base).join(path)
                };
                if !guard.files.contains(&path) {
                    included.push(path.clone());
                    guard.files.push(path);
                }
            }
        }
        // The includes inside an included file, whether or not its condition holds anywhere
        // now: a branch checked out later can make it hold. As deep as git follows them.
        let mut depth = 0;
        while !included.is_empty() && depth < MAX_INCLUDE_DEPTH {
            depth += 1;
            let mut next = Vec::new();
            for file in std::mem::take(&mut included) {
                if !file.is_file() {
                    continue;
                }
                for path in includes_in(&file)? {
                    if !guard.files.contains(&path) {
                        next.push(path.clone());
                        guard.files.push(path);
                    }
                }
            }
            included = next;
        }
        // A global attributes file the owner chose, wherever it is. After the includes, so one
        // that names an included configuration file is refused too.
        for attributes in owner_setting(|config| &config.attributes_file) {
            // Mestari's own git reads a relative one here, gh's in the main checkout.
            // The directory resolved, the name as written: a symlink a branch committed at the
            // name doesn't make the owner's setting name the configuration.
            let canonical = |p: &Path| match (p.parent(), p.file_name()) {
                (Some(dir), Some(name)) => std::fs::canonicalize(dir)
                    .map(|d| d.join(name))
                    .unwrap_or_else(|_| p.to_path_buf()),
                _ => p.to_path_buf(),
            };
            for base in [worktree, main_checkout.as_path()] {
                let path = base.join(&attributes);
                // Ordinary git work writes `branch.*` entries to a configuration file, which a
                // byte-for-byte comparison would take for tampering, and comparing it only as
                // entries would miss attribute lines in a `branch` section: refused.
                if guard
                    .files
                    .iter()
                    .filter(|f| !guard.raw.contains(f))
                    .any(|f| canonical(f) == canonical(&path))
                {
                    bail!(
                        "core.attributesFile names {}, which is a git configuration file; Paja \
                         can't tell attribute changes there from ordinary git work. Point \
                         core.attributesFile at a file of its own (`git config \
                         core.attributesFile <path>`) and run again",
                        path.display()
                    );
                }
                // Attributes are compared byte for byte.
                if !guard.raw.contains(&path) {
                    guard.raw.push(path.clone());
                }
                if !guard.files.contains(&path) {
                    guard.files.push(path);
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(common.join("worktrees")) {
            for entry in entries.flatten() {
                let dir = entry.path();
                // A worktree another run (a pool's other worker) is adding right now has no
                // `gitdir` or `commondir` with content yet, and gets them in a moment: that is
                // not a change to an existing worktree. Watching starts with its next snapshot.
                let written =
                    |name: &str| read_regular(&dir.join(name)).is_some_and(|b| !b.is_empty());
                if dir != own && !(written("gitdir") && written("commondir")) {
                    continue;
                }
                for name in ["gitdir", "commondir", "config.worktree"] {
                    guard.others.push(dir.join(name));
                }
                // `gitdir` names the worktree's `.git` file, which points back here.
                if let Some(link) = read_regular(&dir.join("gitdir")) {
                    let link = String::from_utf8_lossy(&link).trim().to_string();
                    if !link.is_empty() {
                        guard.others.push(PathBuf::from(link));
                    }
                }
            }
        }
        // A file reached by two spellings stays watched under both: a symlink between them
        // could be swapped for a file later, and only the spelling it no longer reaches would
        // show it.
        guard.others.retain(|path| !guard.files.contains(path));
        guard.others_snapshot = guard.others.iter().map(|p| read_regular(p)).collect();
        guard.snapshot = guard.read();
        Ok(guard)
    }

    pub(super) fn read(&self) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut hooks: Vec<PathBuf> = self
            .hooks
            .iter()
            .flat_map(|dir| {
                std::fs::read_dir(dir)
                    .map(|entries| entries.flatten().map(|e| e.path()).collect::<Vec<_>>())
                    .unwrap_or_default()
            })
            .collect();
        hooks.sort();
        self.files
            .iter()
            .chain(&hooks)
            .map(|path| {
                let raw = read_regular(path);
                let content = if self.raw.contains(path) || !self.files.contains(path) {
                    raw
                } else {
                    // A file git can't parse is kept whole, behind a marker no listing starts
                    // with, so the message never reads its text as entries.
                    raw.map(|bytes| parsed_config(path, bytes))
                };
                (path.clone(), content)
            })
            .collect()
    }

    /// Fails, before Mestari runs git again, when anything changed since the snapshot.
    pub(super) fn check(&self, what: &str) -> Result<()> {
        let now = self.read();
        let others: Vec<String> = self
            .others
            .iter()
            .zip(&self.others_snapshot)
            .filter(|(path, before)| {
                let after = read_regular(path);
                after.is_some() && after != **before
            })
            .map(|(path, _)| path.display().to_string())
            .collect();
        if now != self.snapshot || !others.is_empty() {
            let before = |path: &PathBuf| self.snapshot.iter().find(|(p, _)| p == path);
            let mut changed: Vec<String> = now
                .iter()
                .filter(|entry| !self.snapshot.contains(entry))
                .chain(self.snapshot.iter().filter(|entry| !now.contains(entry)))
                .map(|(path, _)| path)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|path| {
                    let shown = path.display().to_string();
                    // A configuration file says which entries changed, so a person can tell
                    // what wrote it.
                    let after = now
                        .iter()
                        .find(|(p, _)| p == path)
                        .and_then(|(_, c)| c.as_ref());
                    let was = before(path).and_then(|(_, c)| c.as_ref());
                    match (was, after) {
                        (Some(was), Some(after))
                            if self.files.contains(path) && !self.raw.contains(path) =>
                        {
                            let entries = config_changes(was, after);
                            if entries.is_empty() {
                                shown
                            } else {
                                format!("{shown}: {}", entries.join("; "))
                            }
                        }
                        (None, Some(_)) => format!("{shown}: added"),
                        (Some(_), None) => format!("{shown}: removed"),
                        _ => shown,
                    }
                })
                .chain(others)
                .collect();
            changed.sort();
            changed.dedup();
            return Err(Tampered(format!(
                "git's configuration, hooks or attributes changed while {what} ran ({}), so \
                 Paja stopped before running git there again; a person must check and restore \
                 those files before running Paja again. The agent may have changed them, or \
                 another program writing to the same repository meanwhile (an editor, another \
                 session, a `git worktree add`), or your own edits",
                changed.join(", ")
            ))
            .into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_items_run_names_the_step_its_agents_spend_for() {
        let step = |round| LiveStep {
            repo: "acme/app".to_string(),
            number: 5,
            round,
            role: "build".to_string(),
            reviewer: None,
        };
        // Outside a run (a planner, a spec draft), naming a step does nothing.
        live_step(Some(step(1)));
        assert_eq!(current_live_step(), None);
        {
            let _run = live_scope();
            assert_eq!(current_live_step(), None);
            live_step(Some(step(1)));
            assert_eq!(current_live_step(), Some(step(1)));
            {
                // A scope inside it starts with no step and gives the outer one back.
                let _inner = live_scope();
                assert_eq!(current_live_step(), None);
            }
            assert_eq!(current_live_step(), Some(step(1)));
            // The arbiter's spend goes in no round, so it names none.
            live_step(None);
            assert_eq!(current_live_step(), None);
        }
        assert_eq!(current_live_step(), None);
        // Another thread has a scope of its own.
        let _run = live_scope();
        live_step(Some(step(2)));
        std::thread::spawn(|| assert_eq!(current_live_step(), None))
            .join()
            .unwrap();
    }

    #[test]
    fn a_command_line_is_measured_as_windows_quotes_it() {
        let mut cmd = Command::new("ab");
        cmd.args(["c\"d", "e\\"]);
        // Each argument and the program: its length, quotes and a space, a `\` per `"` or `\`.
        assert_eq!(
            command_line_length(&cmd),
            (2 + 3) + (3 + 3 + 1) + (2 + 3 + 1)
        );
    }

    #[test]
    fn a_harness_goes_on_the_command_line_in_a_file_or_is_refused() {
        // The command line is the program, the harness arguments and `extra` characters more.
        let build = |extra: usize| {
            move |harness: [String; 2]| -> Result<Command> {
                let mut cmd = Command::new("claude");
                cmd.args(harness).arg("x".repeat(extra));
                Ok(cmd)
            }
        };
        let args = |cmd: &Command| -> Vec<String> {
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let unused = |_: &str| -> Result<String> { panic!("no file is needed") };
        // A harness that fits stays on the command line.
        let cmd = fit_harness("rules", unused, build(100)).unwrap();
        assert_eq!(args(&cmd)[..2], ["--append-system-prompt", "rules"]);
        // One that doesn't goes in the file, which gets the whole harness.
        let long = "r".repeat(COMMAND_LINE_BUDGET);
        let written = std::cell::RefCell::new(String::new());
        let write = |text: &str| -> Result<String> {
            *written.borrow_mut() = text.to_string();
            Ok("/h.md".to_string())
        };
        let cmd = fit_harness(&long, write, build(100)).unwrap();
        assert_eq!(args(&cmd)[..2], ["--append-system-prompt-file", "/h.md"]);
        assert_eq!(*written.borrow(), long);
        // An empty harness never makes a file, and a line too long without the harness too is
        // refused, naming its longest argument.
        let err = fit_harness("", unused, build(COMMAND_LINE_BUDGET)).unwrap_err();
        assert!(err.to_string().contains("over Paja's budget"), "{err}");
        let write = |_: &str| -> Result<String> { Ok("/h.md".to_string()) };
        let err = fit_harness(&long, write, build(COMMAND_LINE_BUDGET)).unwrap_err();
        assert!(
            err.to_string().contains("its longest argument starts `xxx"),
            "{err}"
        );
    }

    #[test]
    fn code_gets_every_git_config_entry_it_is_counted_and_no_graft_hint() {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new("git")
            .args(["init", "-q"])
            .arg(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(dir.path())
            .args(["config", "--get", "advice.graftFileDeprecated"]);
        without_credentials(&mut cmd, dir.path(), git_identity(dir.path()));
        // Every entry the count names is set, so git neither stops on a missing key nor drops
        // one.
        let envs: std::collections::HashMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect();
        let count: usize = envs["GIT_CONFIG_COUNT"].parse().unwrap();
        for i in 0..count {
            assert!(envs.contains_key(&format!("GIT_CONFIG_KEY_{i}")), "key {i}");
            assert!(
                envs.contains_key(&format!("GIT_CONFIG_VALUE_{i}")),
                "value {i}"
            );
        }
        assert!(!envs.contains_key(&format!("GIT_CONFIG_KEY_{count}")));
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "false");
    }

    #[test]
    fn the_identity_and_owner_settings_are_the_last_values_git_reads() {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        run(&["init", "-q"]);
        run(&["config", "--add", "user.name", "First"]);
        run(&["config", "--add", "user.name", "Second"]);
        run(&["config", "user.email", "x@example.com"]);
        run(&["config", "--add", "core.hooksPath", "one"]);
        run(&["config", "--add", "core.hooksPath", "two"]);
        run(&["config", "core.attributesFile", "attrs"]);
        run(&["config", "include.path", "extra.cfg"]);
        // An email with no `=` at all is unset, as `git config user.email` reads it.
        let config = dir.path().join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str("[user]\n\temail\n");
        std::fs::write(&config, text).unwrap();

        let identity = git_identity(dir.path());
        let get = |key: &str| identity.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
        assert_eq!(get("GIT_AUTHOR_NAME").map(String::as_str), Some("Second"));
        assert_eq!(
            get("GIT_COMMITTER_NAME").map(String::as_str),
            Some("Second")
        );
        assert_eq!(get("GIT_AUTHOR_EMAIL"), None);

        let owner = owner_config(dir.path()).unwrap();
        assert_eq!(owner.hooks_path.as_deref(), Some("two"));
        assert_eq!(owner.attributes_file.as_deref(), Some("attrs"));
        // Only the repository's own: the machine's global configuration may have includes too.
        let own: Vec<_> = owner
            .includes
            .iter()
            .filter(|(origin, _)| origin.ends_with(".git/config"))
            .collect();
        assert_eq!(own.len(), 1, "{:?}", owner.includes);
        assert_eq!(own[0].1, "extra.cfg");
    }

    #[test]
    fn a_config_is_parsed_from_the_bytes_read_not_the_file_as_it_is_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        let (benign, hostile) = (
            b"[core]\n\tbare = false\n".to_vec(),
            b"[core]\n\tfsmonitor = evil\n".to_vec(),
        );
        // Read as the hostile bytes while the file already holds the benign ones again: what
        // is kept for those bytes is their own entries, never the file's.
        std::fs::write(&path, &benign).unwrap();
        let entries = parsed_config(&path, hostile.clone());
        assert!(String::from_utf8_lossy(&entries).contains("core.fsmonitor\nevil"));
        assert_eq!(parsed_config(&path, hostile), entries);
        let other = parsed_config(&path, benign);
        assert_ne!(other, entries);
        assert!(String::from_utf8_lossy(&other).contains("core.bare\nfalse"));
        // Bytes git can't parse are kept whole, behind the marker.
        let broken = parsed_config(&path, b"[core\n".to_vec());
        assert!(broken.starts_with(UNPARSED));
    }

    #[test]
    fn only_the_clis_own_rejection_of_the_flag_counts() {
        let rejection = "error: option '--permission-mode <mode>' argument 'auto' is invalid.";
        assert!(rejects_auto_mode(rejection.as_bytes()));
        assert!(rejects_auto_mode(
            b"error: unknown option '--permission-mode'"
        ));
        // Stderr that merely mentions the flag, or has no stderr at all (the session's JSON is
        // on stdout, which is never looked at), is no rejection.
        assert!(!rejects_auto_mode(b"using --permission-mode auto"));
        assert!(!rejects_auto_mode(b"boom"));
        assert!(!rejects_auto_mode(b""));
    }

    #[test]
    fn git_data_under_the_environments_gets_no_mount_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let (envs, repo) = (dir.path().join("envs"), dir.path().join("repo"));
        let scratch = envs.join("recommend-1-0").join(".git");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        assert_eq!(sandbox_mounts(envs.clone(), scratch), vec![envs.clone()]);
        assert_eq!(
            sandbox_mounts(envs.clone(), repo.join(".git")),
            [envs, repo.join(".git")]
        );
    }

    #[test]
    fn a_stream_folds_into_its_result_with_the_latest_window() {
        let stream = [
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","utilization":0.5,"resetsAt":1}}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.9,"resetsAt":2}}"#,
            r#"{"type":"result","is_error":false,"result":"done","num_turns":3}"#,
        ]
        .join("\n");
        let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
        assert_eq!(folded["result"], "done");
        assert_eq!(folded["rate_limit_info"]["utilization"], 0.9);
        // A result's own object wins; a single JSON value and a stream with no result stay as is.
        let own = r#"{"type":"result","rate_limit_info":{"status":"allowed"}}"#;
        let both = format!(
            "{}\n{own}",
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#
        );
        let folded: Value = serde_json::from_slice(&fold_stream(both.as_bytes())).unwrap();
        assert_eq!(folded["rate_limit_info"]["status"], "allowed");
        assert_eq!(fold_stream(own.as_bytes()), own.as_bytes());
        assert_eq!(fold_stream(b"a\nb"), b"a\nb");
    }

    /// A real Claude Code stream at the usage limit (`tests/fixtures/usage-limit-stream.jsonl`):
    /// Claude Code 2.1.332 run with `-p --output-format stream-json --verbose`, its API answering
    /// 429 with a rejected five-hour window, with its `init` message dropped and its ids replaced.
    /// The step is a usage limit, and it resumes when the window resets, though the text carries
    /// no epoch.
    #[test]
    fn a_real_stream_at_the_limit_is_a_usage_limit_with_its_reset_time() {
        let stream = include_str!("../../tests/fixtures/usage-limit-stream.jsonl");
        let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
        assert_eq!(folded["type"], "result");
        assert_eq!(folded["is_error"], true);
        // The text says when in words, never as an epoch.
        let text = folded["result"].as_str().unwrap();
        assert!(text.starts_with("You've hit your"), "{text}");
        assert!(!text.contains('|'), "{text}");
        let err = anyhow::Error::new(ClaudeFailed(text.to_string(), Some(folded)));
        let limit = usage_limit(&err).expect("a 429 is a usage limit");
        // 2026-11-30 15:00:00 UTC, the rejected window's `resetsAt` ("resets 3pm (UTC)" in the text).
        assert_eq!(limit.resets_at, Some(1_796_050_800_000));
    }

    #[test]
    fn only_a_rejected_window_says_when_a_limit_resets() {
        let window = |status: &str| serde_json::json!({"rate_limit_info": {"status": status, "resetsAt": 1_796_050_800u64}});
        assert_eq!(
            reset_time(Some(&window("rejected")), ""),
            Some(1_796_050_800_000)
        );
        // A window that still allows requests is not the limit that stopped the step.
        assert_eq!(reset_time(Some(&window("allowed_warning")), ""), None);
        // A `resets_at` field of the result's own comes first.
        let mut both = window("rejected");
        both["resets_at"] = serde_json::json!(1_795_804_200u64);
        assert_eq!(reset_time(Some(&both), ""), Some(1_795_804_200_000));
    }

    #[test]
    fn agents_always_run_in_auto_mode_and_never_bypass_permissions() {
        for settings in [None, Some("{}".to_string())] {
            for read_only in [false, true] {
                let args = claude_args(
                    settings.clone(),
                    ["--append-system-prompt".to_string(), String::new()],
                    read_only,
                    &[],
                    &["Read"],
                    None,
                );
                let at = args.iter().position(|a| a == "--permission-mode").unwrap();
                assert_eq!(args[at + 1], "auto", "{args:?}");
                assert_eq!(args.iter().filter(|a| *a == "--permission-mode").count(), 1);
                assert!(args.iter().any(|a| a == "--tools"), "{args:?}");
                for arg in &args {
                    assert!(!arg.contains("bypassPermissions"), "{args:?}");
                    assert!(!arg.contains("dangerously-skip-permissions"), "{args:?}");
                    assert!(!arg.contains("acceptEdits"), "{args:?}");
                }
            }
        }
    }

    #[test]
    fn a_broken_hook_command_fails_the_self_test_and_is_named() {
        let tmp = tempfile::tempdir().unwrap();
        // The command Claude Code would run, pointing at a hook binary that isn't there.
        let command = hook_command(
            &tmp.path().join("no-such-paja"),
            tmp.path(),
            tmp.path(),
            &tmp.path().join("stamp"),
            false,
            &["cargo".to_string()],
        )
        .unwrap();
        let why = self_test_hook(&command, tmp.path(), false)
            .unwrap_err()
            .to_string();
        assert!(why.contains("failed its self-test"), "{why}");
        assert!(why.contains(&command), "{why}");
    }

    /// A working hook command, built by `hook_command` and run through the shell by
    /// `self_test_hook`, passes: a quoting regression shows up here without a smoke run. The
    /// stand-in hook blocks only a push and checks that it got every word, through paths with
    /// a space and a quote.
    #[cfg(unix)]
    #[test]
    fn a_working_hook_command_passes_the_self_test_through_the_shell() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let odd = tmp.path().join("it's a dir");
        std::fs::create_dir(&odd).unwrap();
        let exe = odd.join("paja");
        let (root, home, stamp) = (odd.join("work tree"), odd.join("home"), odd.join("stamp"));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh
                 [ \"$1 $2 $4 $6 $8\" = 'hook --root --home --stamp --programs' ] || exit 1
                 [ \"$3|$5|$7\" = '{}|{}|{}' ] || exit 1
                 input=$(cat)
                 case \"$input\" in *'git push'*) echo \"Blocked by Paja's deny-list\" >&2; exit 2 ;; esac
                 exit 0
",
                root.display().to_string().replace('\'', "'\\''"),
                home.display().to_string().replace('\'', "'\\''"),
                stamp.display().to_string().replace('\'', "'\\''"),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let command =
            hook_command(&exe, &root, &home, &stamp, false, &["cargo".to_string()]).unwrap();
        self_test_hook(&command, &root, false).unwrap();
        // A command whose words the stand-in doesn't get as expected (here `--read-only` where
        // it wants `--programs`) fails, so the pass above came from the words arriving intact.
        let read_only = hook_command(&exe, &root, &home, &stamp, true, &[]).unwrap();
        assert!(self_test_hook(&read_only, &root, true).is_err());
    }

    #[test]
    fn config_changes_name_each_entry_and_hide_credentials() {
        let listing = |entries: &[(&str, &str)]| -> Vec<u8> {
            entries
                .iter()
                .flat_map(|(n, v)| format!("{n}\n{v}\0").into_bytes())
                .collect()
        };
        let before = listing(&[
            ("core.repositoryformatversion", "0"),
            ("remote.origin.url", "https://example.invalid/r"),
            ("http.extraheader", "Authorization: old"),
        ]);
        let after = listing(&[
            ("core.repositoryformatversion", "1"),
            ("extensions.relativeworktrees", "true"),
            ("http.extraheader", "Authorization: new"),
        ]);
        let changes = config_changes(&before, &after);
        assert_eq!(
            changes,
            [
                "core.repositoryformatversion: `0` -> `1`",
                "extensions.relativeworktrees added (`true`)",
                "http.extraheader: (value hidden) -> (value hidden)",
                "remote.(hidden).url removed",
            ]
        );
        // No credential reaches the message, in a value or in a name.
        let secret = "ghs_s3cr3t";
        let with_url = listing(&[
            (
                "remote.origin.url",
                &format!("https://x-access-token:{secret}@example.invalid/r"),
            ),
            (
                "url.https://u:pw@example.invalid/.insteadof",
                "https://example.invalid/",
            ),
            ("core.sshcommand", &format!("ssh -o User=me@{secret}")),
        ]);
        let changes = config_changes(&before, &with_url).join("; ");
        assert!(
            !changes.contains(secret) && !changes.contains("pw@"),
            "{changes}"
        );
        assert!(
            changes.contains("url.(hidden).insteadof added"),
            "{changes}"
        );
        // A file git can't parse is named, not read as entries.
        let unparsed = [UNPARSED, b"[core]\n\teditor = x\n[broken\n".as_slice()].concat();
        assert!(config_changes(&before, &unparsed).is_empty());
        assert!(config_changes(&unparsed, &before).is_empty());
        assert!(config_changes(&before, &before).is_empty());
        let long = listing(&[("init.defaultbranch", &"x".repeat(200))]);
        let cut = config_changes(&[], &long);
        assert!(cut[0].ends_with("…`)"), "{cut:?}");
        // Only settings known to hold plain values show them: command lines can hide a secret
        // with no marker, paths a local user name. A backtick can't end the code span.
        let commands = listing(&[
            ("core.sshcommand", "sshpass -p hunter2 ssh"),
            ("core.pager", "FOO_TOKEN=abc less"),
            ("core.abbrev", "1`2"),
            ("core.alternaterefscommand", "evil"),
            ("core.hookspath", "/home/someone/hooks"),
            ("safe.directory", "/home/someone/r"),
        ]);
        assert_eq!(
            config_changes(&[], &commands),
            [
                "core.abbrev added (`1'2`)",
                "core.alternaterefscommand added ((value hidden))",
                "core.hookspath added ((value hidden))",
                "core.pager added ((value hidden))",
                "core.sshcommand added ((value hidden))",
                "safe.directory added ((value hidden))",
            ]
        );
        // A subsection outside the plain sections can hold a local path or a bare token.
        let named = listing(&[
            ("includeif.gitdir:/home/someone/work/.path", "/x"),
            ("credential.abc123token.helper", ""),
            ("core.def456token.x", "1"),
        ]);
        let shown = config_changes(&[], &named).join("; ");
        assert!(!shown.contains("/home/someone"), "{shown}");
        assert!(!shown.contains("abc123token"), "{shown}");
        assert!(!shown.contains("def456token"), "{shown}");
        assert!(shown.contains("includeif.(hidden).path added"), "{shown}");
        // A rewritten config names the first entries and counts the rest.
        let many: Vec<(String, String)> = (0..30)
            .map(|i| (format!("core.k{i:02}"), i.to_string()))
            .collect();
        let many: Vec<(&str, &str)> = many.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let capped = config_changes(&[], &listing(&many));
        assert_eq!(capped.len(), MAX_CHANGES_SHOWN + 1, "{capped:?}");
        assert_eq!(capped.last().unwrap(), "and 10 more");
    }

    #[test]
    fn a_tamper_stop_names_the_configuration_entries_that_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&main)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ]);
        let worktree = tmp.path().join("work");
        run(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        let guard = GitGuard::new(&worktree).unwrap();
        guard.check("nothing").unwrap();
        // A branch entry is the agent's own business and still doesn't count.
        run(&["config", "branch.x.remote", "origin"]);
        guard.check("nothing").unwrap();
        run(&["config", "extensions.example", "true"]);
        let err = format!("{:#}", guard.check("the agent").unwrap_err());
        assert!(err.contains("extensions.example added (`true`)"), "{err}");
        assert!(!err.contains("branch.x"), "{err}");
        // A configuration git can't parse is named, and none of its text is shown.
        let guard = GitGuard::new(&worktree).unwrap();
        let config = git(&worktree, &["rev-parse", "--git-common-dir"]).unwrap();
        let config = worktree.join(config).join("config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str("\n[broken\n");
        std::fs::write(&config, text).unwrap();
        let err = format!("{:#}", guard.check("the agent").unwrap_err());
        assert!(err.contains("config"), "{err}");
        assert!(
            !err.contains("repositoryformatversion") && !err.contains("[core]"),
            "{err}"
        );
    }

    #[test]
    fn guard_ignores_a_worktree_being_added_but_not_a_changed_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let main = dir.join("main");
        std::fs::create_dir_all(&main).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&main)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ]);
        let worktree = dir.join("work");
        run(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        run(&["worktree", "add", "-q", dir.join("other").to_str().unwrap()]);
        let admin = main.join(".git/worktrees");
        // Another worker's `git worktree add` caught halfway: `gitdir` written, `commondir` not.
        let adding = admin.join("adding");
        std::fs::create_dir_all(&adding).unwrap();
        std::fs::write(
            adding.join("gitdir"),
            dir.join("adding/.git").to_str().unwrap(),
        )
        .unwrap();
        let guard = GitGuard::new(&worktree).unwrap();
        std::fs::write(adding.join("commondir"), "../..\n").unwrap();
        guard.check("another run").unwrap();
        // A worktree that was complete is still watched.
        std::fs::write(admin.join("other/commondir"), "/elsewhere\n").unwrap();
        let err = format!("{:#}", guard.check("the agent").unwrap_err());
        assert!(err.contains("other"), "{err}");
    }

    // macOS file systems refuse a name that isn't UTF-8, so the path can't be made there.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn hook_settings_refuses_a_worktree_whose_path_is_not_utf8() {
        // Claude Code's hook command is a string: a worktree it can't name gets no agent, not
        // one without its hook. Environments live under the home, whose own path the run
        // refuses first, so only this test reaches the hook's refusal.
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::at(tmp.path().join("home")).unwrap();
        let root = tmp.path().join(std::ffi::OsStr::from_bytes(b"work-\xff"));
        std::fs::create_dir_all(&root).unwrap();
        let err = hook_settings(&root, &home, false, &[]).unwrap_err();
        assert!(format!("{err:#}").contains("is not valid UTF-8"), "{err:#}");
    }

    #[test]
    fn only_flags_the_rebuilt_index_drops_count_as_hidden() {
        let before = "h a.txt\nS out/b.txt\nS in/c.txt\nh kept.txt\nH d.txt\n";
        // Sparse checkout puts `S` back outside its cone, `core.ignoreStat` puts `h` back.
        let after = "H a.txt\nS out/b.txt\nH in/c.txt\nh kept.txt\nH d.txt\n";
        assert_eq!(hidden_by_flags(before, after), ["a.txt", "in/c.txt"]);
    }

    #[test]
    fn guard_watches_a_relative_include_against_the_file_that_names_it() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&main)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ]);
        let worktree = tmp.path().join("work");
        run(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        // The repository's config includes `extra/one.inc`, which includes `two.inc` beside it
        // (not yet there: it could be created), and `three.inc` is named only conditionally.
        std::fs::create_dir_all(main.join(".git/extra")).unwrap();
        std::fs::write(
            main.join(".git/extra/one.inc"),
            "[include]\n\tpath = two.inc\n",
        )
        .unwrap();
        run(&["config", "include.path", "extra/one.inc"]);
        run(&["config", "includeIf.onbranch:nope.path", "three.inc"]);
        // Inside `three.inc`, whose condition holds nowhere now: `four.inc` beside it.
        std::fs::write(
            main.join(".git/three.inc"),
            "[include]\n\tpath = four.inc\n",
        )
        .unwrap();
        // Active only in the main checkout, on its branch, where gh runs git: what it includes
        // in turn is listed only from there.
        let branch = Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(["branch", "--show-current"])
            .output()
            .unwrap();
        let branch = String::from_utf8_lossy(&branch.stdout).trim().to_string();
        std::fs::write(main.join(".git/main.inc"), "[include]\n\tpath = more.inc\n").unwrap();
        run(&[
            "config",
            &format!("includeIf.onbranch:{branch}.path"),
            "main.inc",
        ]);
        let guard = GitGuard::new(&worktree).unwrap();
        let canonical = |p: &Path| {
            let parent = std::fs::canonicalize(p.parent().unwrap()).unwrap();
            parent.join(p.file_name().unwrap())
        };
        let watched: Vec<PathBuf> = guard
            .files
            .iter()
            .filter(|p| p.parent().is_some_and(|d| d.exists()))
            .map(|p| canonical(p))
            .collect();
        for expected in [
            main.join(".git/extra/one.inc"),
            main.join(".git/extra/two.inc"),
            main.join(".git/three.inc"),
            main.join(".git/main.inc"),
            main.join(".git/more.inc"),
            main.join(".git/four.inc"),
        ] {
            let expected = canonical(&expected);
            assert!(
                watched.contains(&expected),
                "{} not in {watched:?}",
                expected.display()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn guard_fails_closed_on_an_include_git_cannot_expand() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        std::fs::create_dir_all(&repo).unwrap();
        git(&["init", "-q"]);
        // Inactive, so `git config --list` reads past it; only the path listing must expand it.
        git(&[
            "config",
            "includeIf.onbranch:nope.path",
            "~no-such-user-for-paja/x.inc",
        ]);
        let err = GitGuard::new(&repo)
            .err()
            .expect("an include git can't expand");
        assert!(
            format!("{err:#}").contains("fix the include.path"),
            "{err:#}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn guard_fails_closed_on_a_repository_path_with_a_line_break() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("two\nlines");
        std::fs::create_dir_all(&repo).unwrap();
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["init", "-q"])
            .output()
            .unwrap();
        assert!(out.status.success(), "git init: {}", tail(&out));
        let err = GitGuard::new(&repo)
            .err()
            .expect("a path git prints on two lines");
        assert!(format!("{err:#}").contains("not 2"), "{err:#}");
    }

    #[cfg(unix)]
    #[test]
    fn guard_fails_closed_on_a_hooks_path_or_attributes_file_git_cannot_expand() {
        for (section, name) in [("core", "hooksPath"), ("core", "attributesFile")] {
            let tmp = tempfile::tempdir().unwrap();
            let repo = tmp.path().join("repo");
            let worktree = tmp.path().join("wt");
            std::fs::create_dir_all(&repo).unwrap();
            let git = |args: &[&str]| {
                let out = Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                    .args(args)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "git {args:?}: {}", tail(&out));
            };
            git(&["init", "-q", "-b", "main"]);
            git(&["commit", "-q", "--allow-empty", "-m", "c"]);
            git(&[
                "worktree",
                "add",
                "-q",
                "-b",
                "other",
                worktree.to_str().unwrap(),
            ]);
            // Only the main checkout, on `main`, reads it: the worktree's own git, and so the
            // guard's first `rev-parse` there, never does.
            let included = tmp.path().join("main-only.inc");
            let entry = format!("[{section}]\n\t{name} = ~no-such-user-for-paja/x\n");
            std::fs::write(&included, entry).unwrap();
            git(&[
                "config",
                "includeIf.onbranch:main.path",
                included.to_str().unwrap(),
            ]);
            let err = GitGuard::new(&worktree)
                .err()
                .unwrap_or_else(|| panic!("a {name} git can't expand"));
            assert!(
                format!("{err:#}").contains("core.hooksPath or core.attributesFile entry"),
                "{name}: {err:#}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn guard_fails_closed_on_an_include_git_cannot_expand_inside_an_included_file() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        std::fs::create_dir_all(&repo).unwrap();
        git(&["init", "-q"]);
        // The repository's own listing is fine; only reading the inactive included file meets
        // the entry git can't expand.
        git(&["config", "includeIf.onbranch:nope.path", "inner.inc"]);
        std::fs::write(
            repo.join(".git/inner.inc"),
            "[include]\n\tpath = ~no-such-user-for-paja/x.inc\n",
        )
        .unwrap();
        let err = GitGuard::new(&repo)
            .err()
            .expect("an include git can't expand");
        assert!(
            format!("{err:#}").contains("listing the includes in"),
            "{err:#}"
        );
    }
    #[test]
    fn guard_watches_hooks_and_attributes_an_include_sets_only_in_the_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&main)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ]);
        let worktree = tmp.path().join("work");
        run(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        let branch = run(&["branch", "--show-current"]);
        let (hooks, attrs) = (
            tmp.path().join("owner-hooks"),
            tmp.path().join("owner-attrs"),
        );
        // Written by git, which quotes a Windows path's backslashes.
        let onlymain = main.join(".git/onlymain");
        for (key, value) in [("core.hooksPath", &hooks), ("core.attributesFile", &attrs)] {
            run(&[
                "config",
                "-f",
                onlymain.to_str().unwrap(),
                key,
                value.to_str().unwrap(),
            ]);
        }
        run(&[
            "config",
            &format!("includeIf.onbranch:{branch}.path"),
            "onlymain",
        ]);
        let guard = GitGuard::new(&worktree).unwrap();
        assert!(guard.hooks.contains(&hooks), "{:?}", guard.hooks);
        assert!(guard.files.contains(&attrs), "{:?}", guard.files);
        assert!(guard.raw.contains(&attrs), "{:?}", guard.raw);
    }

    #[test]
    fn guard_watches_a_relative_attributes_file_in_the_main_checkout() {
        // Removed when the test ends, passing or not.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let main = dir.join("main");
        std::fs::create_dir_all(&main).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&main)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", tail(&out));
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=paja",
            "-c",
            "user.email=paja@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "seed",
        ]);
        let worktree = dir.join("work");
        run(&["worktree", "add", "-q", worktree.to_str().unwrap()]);
        std::fs::write(main.join("attrs"), "").unwrap();
        std::fs::write(worktree.join("attrs"), "").unwrap();
        let canonical = |p: &Path| std::fs::canonicalize(p).ok();
        let expected = [main.join("attrs"), worktree.join("attrs")].map(|p| canonical(&p).unwrap());
        let watched = |guard: &GitGuard, list: &str| -> Vec<PathBuf> {
            let paths = if list == "raw" {
                &guard.raw
            } else {
                &guard.files
            };
            paths.iter().filter_map(|p| canonical(p)).collect()
        };
        // Before the setting, neither file is watched; after it, both are, byte for byte.
        let guard = GitGuard::new(&worktree).unwrap();
        for path in &expected {
            assert!(
                !watched(&guard, "files").contains(path),
                "{}",
                path.display()
            );
        }
        run(&["config", "core.attributesFile", "attrs"]);
        let guard = GitGuard::new(&worktree).unwrap();
        for path in &expected {
            assert!(
                watched(&guard, "files").contains(path),
                "{}",
                path.display()
            );
            assert!(watched(&guard, "raw").contains(path), "{}", path.display());
        }
        // A branch that commits the worktree's spelling as a symlink to the main checkout's
        // can't fold the two into one: both stay watched byte for byte, so swapping the link
        // for a file later shows, and the owner's setting isn't refused for it.
        #[cfg(unix)]
        {
            std::fs::remove_file(worktree.join("attrs")).unwrap();
            std::os::unix::fs::symlink(main.join("attrs"), worktree.join("attrs")).unwrap();
            let guard = GitGuard::new(&worktree).unwrap();
            for spelling in [main.join("attrs"), worktree.join("attrs")] {
                assert!(
                    guard.raw.contains(&spelling),
                    "{} not raw",
                    spelling.display()
                );
            }
        }
        // An attributes file that is git's own configuration is refused: ordinary git work
        // writes `branch.*` there. Spelled as git spells the common directory, so it is the
        // very path the guard watches as configuration.
        let common = git(
            &worktree,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .unwrap();
        let config = format!("{common}/config");
        run(&["config", "core.attributesFile", &config]);
        let err = GitGuard::new(&worktree).err().unwrap().to_string();
        assert!(
            err.contains("git configuration file") && err.contains("core.attributesFile"),
            "{err}"
        );
        // Another spelling of it too.
        run(&["config", "core.attributesFile", ".git/../.git/config"]);
        let main_config = main.join(".git/config");
        assert!(canonical(&main_config).is_some());
        let err = GitGuard::new(&worktree).err().unwrap().to_string();
        assert!(err.contains("git configuration file"), "{err}");
    }
}
