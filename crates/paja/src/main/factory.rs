//! `paja factory`: the factory `paja run --every --workers` keeps running, its worker count,
//! its plans, its status, its board and its usage check.

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

use paja::home::Home;
use paja::jono;
use paja::mestari;

use super::{emit, Cli};

#[derive(Subcommand)]
pub(super) enum FactoryCommand {
    /// Set the number of workers the repository's factory keeps busy, or show it. A running
    /// factory reads it on its next tick: more workers start then; fewer let running items finish and
    /// start no new ones until the busy workers are under the number.
    // `lanes` is the command's name from before workers were called workers, kept hidden for
    // one release so scripts and agents written for it keep working.
    #[command(alias = "lanes")]
    Workers {
        /// 0 to 32; 0 lets the busy workers finish and starts none. Leave it out to show it.
        #[arg(value_parser = clap::value_parser!(u32).range(0..=paja::mestari::pool::MAX_WORKERS as i64))]
        workers: Option<u32>,
        /// Any path inside the repository (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Which files a work item will likely touch, which the factory admits it by: its `Touches:`
    /// line, else what a short read-only planning agent (the `plan` role) finds on the default
    /// branch. Recorded as `pool.planned`.
    Plan {
        /// The item's issue number.
        number: u64,
        /// Any path inside the repository (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Read `stop now` lines on stdin, as a factory's planner does: the planning agent is
        /// ended with every process it started, and no plan is recorded. Stdin closing stops it
        /// the same way.
        #[arg(long)]
        stop_on_stdin: bool,
    },
    /// The factory: running or stopped, its workers (item, stage, step, time in step, spend,
    /// files), the items waiting and why, and the latest landings.
    Status {
        /// Any path inside the repository (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// The board: every work item as a card in the column of its state (backlog, ready, needs
    /// you, running, done) with its stages, spend and time, plus what was spent today and
    /// yesterday, the usage windows, each worker's recent activity and the newest status changes.
    Board {
        /// Any path inside the repository (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Check the usage window now with one tiny Claude Code session (no tools, the cheapest
    /// model) and record what it found. A window under its limit releases a usage pause, so a
    /// window reset early lets a paused factory go on; a paused factory also checks on its own
    /// every 30 minutes.
    CheckUsage {
        /// Any path inside the repository (default: current directory).
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
}

/// Run one `paja factory` command against `home`.
pub(super) fn run(cli: &Cli, home: &Home, command: &FactoryCommand) -> Result<()> {
    match command {
        FactoryCommand::Workers { workers, repo } => {
            let name = jono::repo_name(home, &std::path::absolute(repo)?)?;
            let report = mestari::pool::workers(home, &name, *workers)?;
            emit(cli, serde_json::to_value(&report)?, || {
                let count = report
                    .workers
                    .map_or("no worker count set".to_string(), |n| {
                        format!("{n} workers")
                    });
                let state = if report.running {
                    "running"
                } else {
                    "not running"
                };
                format!("factory of {}: {count} ({state})", report.repo)
            });
        }
        FactoryCommand::Plan {
            number,
            repo,
            stop_on_stdin,
        } => {
            if *stop_on_stdin {
                // Caught, a signal or console event (a Ctrl-Break on Windows, a hangup) stops
                // the planner as `stop now` does, ending its agent, instead of killing the
                // planner and leaving the agent going. The hint is set first, so even the
                // first one stops it now.
                paja::platform::stop_on_stdin(paja::platform::StopFrom::PoolPlanner);
                paja::platform::catch_interrupts()?;
            }
            let plan = mestari::plan::plan(home, repo, *number)?;
            emit(cli, serde_json::to_value(&plan)?, || {
                format!(
                    "#{} touches ({}{}): {}",
                    plan.number,
                    plan.source,
                    if plan.high_risk { ", high risk" } else { "" },
                    plan.paths.join(", ")
                )
            });
        }
        FactoryCommand::CheckUsage { repo } => {
            let check = mestari::pool::check_usage_now(home, repo)?;
            emit(cli, serde_json::to_value(&check)?, || {
                mestari::pool::describe_check(&check)
            });
        }
        FactoryCommand::Status { repo } => {
            let name = jono::repo_name(home, &std::path::absolute(repo)?)?;
            let status = mestari::pool::status(home, &name)?;
            emit(cli, serde_json::to_value(&status)?, || {
                mestari::pool::describe(&status, paja::events::now_ms())
            });
        }
        FactoryCommand::Board { repo } => {
            let name = jono::repo_name(home, &std::path::absolute(repo)?)?;
            let board = mestari::board::board(home, &name)?;
            emit(cli, serde_json::to_value(&board)?, || {
                mestari::board::describe(&board)
            });
        }
    }
    Ok(())
}
