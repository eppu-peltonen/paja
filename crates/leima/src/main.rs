//! The `leima` command line.

use std::path::PathBuf;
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
    /// Kaava, the standard in effect on the default branch: each file, where it was read from
    /// and what it holds.
    Kaava(KaavaArgs),
}

#[derive(clap::Args)]
struct KaavaArgs {
    /// The repository.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// The branch or commit to read, instead of the default branch (`origin/HEAD`, else
    /// `origin/main`, else `main`).
    #[arg(long)]
    at: Option<String>,
    /// Print one JSON value on stdout, errors as `{"error": "..."}`.
    #[arg(long)]
    json: bool,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Hook(args) => hook(args),
        Command::Kaava(args) => kaava(&args),
    }
}

fn hook(args: leima::hook::Args) -> ExitCode {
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

fn kaava(args: &KaavaArgs) -> ExitCode {
    let read = || -> anyhow::Result<(String, leima::kaava::Kaava)> {
        let on = match &args.at {
            Some(at) => at.clone(),
            None => match leima::git::default_branch(&args.repo, None)? {
                Some((_, name)) => name,
                None => anyhow::bail!(
                    "{} has no default branch (no origin/HEAD, origin/main or main); fetch it \
                     (`git fetch origin`), or name the commit with `--at <branch>`",
                    args.repo.display()
                ),
            },
        };
        let kaava = leima::kaava::read(&args.repo, &on, &on)?;
        Ok((on, kaava))
    };
    match (read(), args.json) {
        (Ok((on, kaava)), true) => {
            let value = serde_json::json!({
                "on": on,
                "commit": kaava.commit,
                "folder": kaava.folder,
                "files": kaava.shown(),
            });
            println!("{value}");
            ExitCode::SUCCESS
        }
        (Ok((on, kaava)), false) => {
            println!(
                "Kaava on {on} ({}), from {}/",
                kaava.commit,
                kaava.folder.name()
            );
            for shown in kaava.shown() {
                let from = if shown.found {
                    "read"
                } else {
                    "missing, default"
                };
                println!("  {} ({from}): {}", shown.path, shown.holds);
            }
            ExitCode::SUCCESS
        }
        (Err(err), true) => {
            println!("{}", serde_json::json!({ "error": format!("{err:#}") }));
            ExitCode::FAILURE
        }
        (Err(err), false) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
