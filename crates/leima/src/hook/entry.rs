//! `leima hook`'s command line and its one run: read a call, judge it, answer with an exit code.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use serde::Deserialize;

use super::notes::{self, Session};
use super::{bounds_for, check, progress, Bounds, HookInput};

/// How long the hook may take before it blocks. Mestari gives Claude Code a longer timeout.
pub const HOOK_DEADLINE_SECS: u64 = 20;

/// The hook's command line, which Mestari writes for `paja hook`. `leima hook` with none of
/// `--root`, `--home`, `--programs`, `--protected` and `--read-only` is in open mode.
#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// The agent's environment: the only place it may change files.
    #[arg(long)]
    pub root: Option<PathBuf>,
    /// The factory's home, which agents never touch.
    #[arg(long)]
    pub home: Option<PathBuf>,
    /// A file the hook touches on every call, so Mestari can tell it really ran.
    #[arg(long)]
    pub stamp: Option<PathBuf>,
    /// For reviewers: block every change, inside the worktree too.
    #[arg(long)]
    pub read_only: bool,
    /// The programs besides local git the agent may run, comma-terminated (`cargo,npm,`;
    /// `,` for none). Without it the hook blocks every call.
    #[arg(long)]
    pub programs: Option<String>,
    /// The names no write may reach besides the built-in ones, from `.paja/protected` on the
    /// default branch, comma-terminated as `--programs`. Without it: the Rust names.
    #[arg(long)]
    pub protected: Option<String>,
    /// Run as the progress hook after a tool call instead, for a session of this many turns: it
    /// judges nothing and only tells the agent how many it has used (`progress.rs`).
    #[arg(long, conflicts_with_all = ["root", "home", "stamp", "read_only", "programs", "protected"])]
    pub turns: Option<u32>,
    /// Run as a stop hook instead: `leima check --quick` here, or given a file (`-` when not),
    /// Mestari's, with the configuration it wrote there (`mestari/agent/deny_list/stop.rs`).
    #[arg(long, num_args = 0..=1, default_missing_value = "-", conflicts_with_all = ["root", "home", "stamp", "read_only", "programs", "protected", "turns"])]
    pub stop: Option<PathBuf>,
}

/// What Claude Code sends a `PreToolUse` hook: the call, and the session that made it.
#[derive(Debug, Deserialize)]
struct Call {
    #[serde(flatten)]
    input: HookInput,
    #[serde(flatten)]
    session: Session,
}

/// Where a call's bounds come from: Mestari's arguments, or in open mode what `open` finds for
/// the session's working directory.
enum Source {
    Sealed(Bounds),
    Open(OpenBounds),
}

/// Open mode's bounds for a session working in the given directory.
pub type OpenBounds = fn(&Path) -> Result<Bounds>;

/// Whether `args` hold any of Mestari's bounds, which make the hook sealed.
fn sealed(args: &Args) -> bool {
    args.root.is_some()
        || args.home.is_some()
        || args.programs.is_some()
        || args.protected.is_some()
        || args.read_only
}

/// `paja hook`: read one tool call on stdin and answer with an exit code Claude Code
/// understands. 0 allows; 2 blocks, with the reason on stderr. Anything but a clear "allow"
/// blocks, a panic included. With `--turns` it is the progress hook instead, which never blocks.
/// Sealed only: without Mestari's bounds it blocks every call.
pub fn run(args: Args) -> ExitCode {
    run_with(args, None)
}

/// `leima hook`: [`run`], and without Mestari's bounds in open mode, with the bounds `open`
/// finds for the session's working directory.
pub fn run_open(args: Args, open: OpenBounds) -> ExitCode {
    run_with(args, Some(open))
}

fn run_with(args: Args, open: Option<OpenBounds>) -> ExitCode {
    if let Some(cap) = args.turns {
        return progress::run(cap);
    }
    // A hook that runs past Claude Code's timeout counts as "allow"; block well before it.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(HOOK_DEADLINE_SECS));
        eprintln!("Blocked: Paja's deny-list hook took too long to decide, so it fails closed");
        std::process::exit(2);
    });
    // A panic would exit 101, which Claude Code treats as "allow"; block instead.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("Blocked: Paja's deny-list hook crashed ({info}), so it fails closed");
        std::process::exit(2);
    }));
    // Proof for Mestari that Claude Code called the hook and it judged the call.
    if let Some(stamp) = &args.stamp {
        let _ = std::fs::write(stamp, b"");
    }
    let fix = match open {
        Some(_) if !sealed(&args) => {
            "fix what it names, and see docs/setup.md for how the hook is registered"
        }
        _ => "rebuild paja from main and restart `paja run`",
    };
    let decision = (|| -> Result<Option<String>> {
        // Read the call first, so the caller's write never meets a closed pipe.
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
        let source = match open {
            Some(open) if !sealed(&args) => Source::Open(open),
            _ => Source::Sealed(bounds_for(args)?),
        };
        let call: Call = serde_json::from_str(&input)?;
        let bounds = match source {
            Source::Sealed(bounds) => bounds,
            Source::Open(open) => open(&call.input.cwd)?,
        };
        decide(&call, &bounds)
    })();
    match decision {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(reason)) => {
            eprintln!("Blocked by Paja's deny-list: {reason}");
            ExitCode::from(2)
        }
        Err(err) => {
            eprintln!(
                "Blocked: Paja's deny-list hook couldn't decide ({err:#}), so it fails closed. \
                 This is a hook setup problem, not the agent's: {fix}"
            );
            ExitCode::from(2)
        }
    }
}

/// Judge `call` within `bounds`, and note what it writes when it is allowed.
fn decide(call: &Call, bounds: &Bounds) -> Result<Option<String>> {
    if let Some(reason) = notes::refusal(&call.session, &call.input, bounds) {
        return Ok(Some(reason));
    }
    let verdict = check(&call.input, bounds)?;
    if verdict.is_none() {
        notes::record(&call.session, &call.input, bounds)?;
    }
    Ok(verdict)
}

#[cfg(all(test, unix))]
mod tests;
