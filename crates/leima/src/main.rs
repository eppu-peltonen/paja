//! The `leima` command line.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Leima: holds a repository's standard for any agent harness.
#[derive(Parser)]
#[command(name = "leima", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Portti, the deny-list hook (Claude Code `PreToolUse`), with the arguments `paja hook`
    /// takes. Reads the call on stdin; exits 2 to block (also on any error) and 0 to allow. No
    /// JSON: Claude Code reads only its exit code and stderr.
    Hook(leima::hook::Args),
}

fn main() -> ExitCode {
    let Command::Hook(args) = Cli::parse().command;
    if args.stop.is_some() {
        // The builder's stop hook runs Mestari's quick checks, which are Paja's.
        eprintln!(
            "`leima hook --stop` is Mestari's stop hook, which runs as `paja hook --stop \
             <config>`; point the Stop hook at paja"
        );
        return ExitCode::FAILURE;
    }
    leima::hook::run(args)
}
