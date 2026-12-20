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
    /// takes, or with none of them in open mode, for a session the person started (bounds from
    /// the worktree and its default branch's standard; docs/safety.md). Reads the call on stdin;
    /// exits 2 to block (also on any error) and 0 to allow. No
    /// JSON: Claude Code reads only its exit code and stderr. With `--stop`, the stop hook:
    /// `leima check --quick` in the current folder, exiting 2 with what failed on stderr.
    Hook(leima::hook::Args),
    /// Kaava, the standard in effect on the default branch: each file, where it was read from
    /// and what it holds.
    Kaava(KaavaArgs),
    /// Vasara's verdict on the commit checked out: the structure rules, then each check, by the
    /// standard on the default branch. Exits 0 when all passed, 2 when one failed (its last
    /// lines on stderr) and 1 on any other error. A pass is stamped in the git directory.
    Check(CheckArgs),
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

#[derive(clap::Args)]
struct CheckArgs {
    /// The checkout.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// The default branch to read the standard from and judge against (a pull request's base,
    /// `origin/main`), instead of `origin/HEAD`, else `origin/main`, else `main`.
    #[arg(long)]
    base: Option<String>,
    /// The structure rules and the quick checks only, on the worktree as it stands, uncommitted
    /// edits included. Never stamped.
    #[arg(long)]
    quick: bool,
    /// Print one JSON value on stdout, errors as `{"error": "..."}`.
    #[arg(long)]
    json: bool,
}

/// How many of a failure's last lines `leima check` puts on stderr.
const TAIL_LINES: usize = 40;

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Hook(args) => hook(args),
        Command::Kaava(args) => kaava(&args),
        Command::Check(args) => check(&args),
    }
}

fn hook(args: leima::hook::Args) -> ExitCode {
    match &args.stop {
        Some(config) if config.as_os_str() == "-" => stop_hook(),
        Some(_) => {
            // Given a file, it is Mestari's stop hook, whose configuration is Paja's. Claude
            // Code's input is taken whole first, so its writer never meets a closed pipe.
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut String::new());
            eprintln!(
                "`leima hook --stop <config>` is Mestari's stop hook, which runs as `paja hook \
                 --stop <config>`; point the Stop hook at paja, or run `leima hook --stop` with no \
                 file"
            );
            ExitCode::FAILURE
        }
        None => leima::hook::run_open(args, leima::session::bounds),
    }
}

/// `leima hook --stop`: the quick check of the current folder. 2 sends the session back, with
/// what failed on stderr; 0 lets it stop; 1 is any other error, which Claude Code shows and
/// lets the session stop. A session already sent back once (Claude Code's `stop_hook_active`)
/// may stop with the failure still there, so one it can't fix never loops until its turns run
/// out.
fn stop_hook() -> ExitCode {
    let mut input = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
    let input: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
    let sent_back_before = input["stop_hook_active"].as_bool() == Some(true);
    match leima::check::check(std::path::Path::new("."), None, true) {
        Ok(report) if report.passed => ExitCode::SUCCESS,
        Ok(report) if sent_back_before => {
            eprintln!(
                "Leima's quick check still fails, and this session was sent back once already, \
                 so it stops anyway; `leima check` judges the commit:\n\n{}",
                report.failure.unwrap_or_default()
            );
            ExitCode::SUCCESS
        }
        Ok(report) => {
            eprintln!(
                "Leima's quick check failed. Fix this, commit, and finish again:\n\n{}",
                report.failure.unwrap_or_default()
            );
            ExitCode::from(2)
        }
        Err(err) => {
            eprintln!("error: leima's stop hook could not run the quick check: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn check(args: &CheckArgs) -> ExitCode {
    let checked = leima::check::check(&args.repo, args.base.as_deref(), args.quick);
    let report = match checked {
        Ok(report) => report,
        Err(err) => return failed(&err, args.json),
    };
    if report.passed && !report.quick {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        if let Err(err) = leima::check::stamp(&args.repo, &report, at) {
            return failed(&err, args.json);
        }
    }
    if args.json {
        println!("{}", serde_json::json!(report));
    } else {
        println!("{}", leima::check::describe(&report));
    }
    if report.passed {
        return ExitCode::SUCCESS;
    }
    if let Some(tail) = report.failure_tail(TAIL_LINES) {
        eprintln!("{tail}");
    }
    ExitCode::from(2)
}

/// An error that kept a command from answering: as JSON on stdout or on stderr, exit 1.
fn failed(err: &anyhow::Error, json: bool) -> ExitCode {
    if json {
        println!("{}", serde_json::json!({ "error": format!("{err:#}") }));
    } else {
        eprintln!("error: {err:#}");
    }
    ExitCode::FAILURE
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
    match read() {
        Ok((on, kaava)) if args.json => {
            let value = serde_json::json!({
                "on": on,
                "commit": kaava.commit,
                "folder": kaava.folder,
                "files": kaava.shown(),
            });
            println!("{value}");
            ExitCode::SUCCESS
        }
        Ok((on, kaava)) => {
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
        Err(err) => failed(&err, args.json),
    }
}
