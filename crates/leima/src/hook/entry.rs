//! `leima hook`'s command line and its one run: read a call, judge it, answer with an exit code.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;

use super::{bounds_for, check, progress, HookInput};

/// How long the hook may take before it blocks. Mestari gives Claude Code a longer timeout.
pub const HOOK_DEADLINE_SECS: u64 = 20;

/// `paja hook`'s command line, which Mestari writes.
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

/// `paja hook`: read one tool call on stdin and answer with an exit code Claude Code
/// understands. 0 allows; 2 blocks, with the reason on stderr. Anything but a clear "allow"
/// blocks, a panic included. With `--turns` it is the progress hook instead, which never blocks.
pub fn run(args: Args) -> ExitCode {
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
    let decision = (|| -> Result<Option<String>> {
        // Read the call first, so the caller's write never meets a closed pipe.
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
        let bounds = bounds_for(args)?;
        let input: HookInput = serde_json::from_str(&input)?;
        check(&input, &bounds)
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
                 This is a hook setup problem, not the agent's: rebuild paja from main and \
                 restart `paja run`"
            );
            ExitCode::from(2)
        }
    }
}
