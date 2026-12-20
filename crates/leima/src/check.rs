//! Vasara's verdict on a commit, which `leima check`, Mestari and a session's stop hook all ask:
//! the standard's structure rules first, then each check command in order ([`run`]). A full
//! check ([`commit`]) judges the commit checked out; a quick one ([`quick`]) judges the worktree
//! as it stands by the structure rules and the quick checks. Both read the standard from the
//! default branch, never from the change, and run commands where the caller's [`Shell`] does.

mod here;
mod run;

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

pub use here::{check, stamp, stamped};
use run::run_quick;
pub use run::{clip_to, judge, printed, run_each, Ended, Failed, Ran, Shell, Verdict};

use crate::kaava::{File, Kaava};
use crate::structure::{self, Judgement};

/// How one check command fared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Failed,
    /// A quick check that ran out of time, which counts as passed.
    TimedOut,
    /// Not run: one before it failed, or the structure rules did.
    NotRun,
}

/// One check command and how it fared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub command: String,
    pub outcome: Outcome,
}

/// What the structure rules found: how many findings the change made worse, and how many were
/// already so on the default branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Structure {
    pub rules: usize,
    pub failed: usize,
    pub inherited: usize,
}

/// Vasara's verdict on a commit or a worktree, as `leima check` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The commit checked out (`HEAD`); in a quick check, the worktree on top of it was judged.
    pub commit: String,
    /// The default branch's commit, whose standard judged it.
    pub standard: String,
    /// The default branch by name (`origin/main`).
    pub on: String,
    pub quick: bool,
    pub structure: Structure,
    pub checks: Vec<Checked>,
    pub passed: bool,
    /// What failed, as a builder is told it; None when it passed.
    pub failure: Option<String>,
    /// A command that failed once and passed when run again on the same commit.
    pub repeated: Option<String>,
}

/// The commit at `head` in the checkout `top`, judged by the standard `kaava` on `on`: the
/// structure rules against the default branch, then, when they pass, the checks, each run by
/// `shell`. `moved` tells what a run of the checks changed in the checkout (None when nothing).
fn commit(
    top: &Path,
    head: &str,
    standard: (&Kaava, &str),
    shell: &mut dyn Shell,
    mut moved: impl FnMut() -> Result<Option<Vec<String>>>,
) -> Result<Report> {
    let (kaava, _) = standard;
    let judgement = structure::check_commit(top, &kaava.structure, &kaava.commit, head)?;
    let mut report = report(head, standard, false, &judgement);
    if !report.passed {
        return Ok(report);
    }
    let mut runs = 0;
    let verdict = judge(&kaava.checks, |part| {
        if runs > 0 {
            eprintln!("leima: `{}` failed; running it once more", part[0]);
        }
        runs += 1;
        let failed = run_each(shell, part)?;
        Ok(Ran {
            failed,
            moved: moved()?,
        })
    })?;
    report.checks = outcomes(&kaava.checks, at_failure(verdict.failed.as_ref()), &[]);
    report.failure = verdict.failure(false);
    report.passed = report.failure.is_none();
    report.repeated = verdict.repeated.map(|failed| failed.command);
    Ok(report)
}

/// The worktree at `top` as it stands, uncommitted edits included, judged by the standard
/// `kaava` on `on`: the structure rules against the default branch, then, when they pass, the
/// quick checks, each run by `shell`. `head` is the commit checked out.
pub fn quick(
    top: &Path,
    head: &str,
    standard: (&Kaava, &str),
    shell: &mut dyn Shell,
) -> Result<Report> {
    let (kaava, _) = standard;
    let judgement = structure::check_worktree(top, &kaava.structure, &kaava.commit)?;
    let mut report = report(head, standard, true, &judgement);
    if !report.passed {
        return Ok(report);
    }
    let quick = run_quick(shell, &kaava.quick)?;
    report.checks = outcomes(&kaava.quick, quick_stopped(&quick), &quick.timed_out);
    report.failure = quick.failed.map(|failed| failed.feedback());
    report.passed = report.failure.is_none();
    Ok(report)
}

/// The report once the structure rules judged: failed with their feedback and no command run,
/// or passed so far.
fn report(head: &str, standard: (&Kaava, &str), quick: bool, judgement: &Judgement) -> Report {
    let (kaava, on) = standard;
    let commands = if quick { &kaava.quick } else { &kaava.checks };
    let failure = (!judgement.failed.is_empty())
        .then(|| structure::feedback(judgement, &kaava.path(File::Structure), on));
    Report {
        commit: head.to_string(),
        standard: kaava.commit.clone(),
        on: on.to_string(),
        quick,
        structure: Structure {
            rules: kaava.structure.len(),
            failed: judgement.failed.len(),
            inherited: judgement.inherited.len(),
        },
        checks: outcomes(commands, None, &[]),
        passed: failure.is_none(),
        failure,
        repeated: None,
    }
    .not_run()
}

impl Report {
    /// The report with every check not run, when the structure rules failed.
    fn not_run(mut self) -> Report {
        if !self.passed {
            for checked in &mut self.checks {
                checked.outcome = Outcome::NotRun;
            }
        }
        self
    }

    /// The last `lines` lines of the failure, for stderr.
    pub fn failure_tail(&self, lines: usize) -> Option<String> {
        let failure = self.failure.as_deref()?;
        let all: Vec<&str> = failure.lines().collect();
        Some(all[all.len().saturating_sub(lines)..].join("\n"))
    }
}

/// Where a run of commands stopped early, and how the command there fared: [`Outcome::Failed`],
/// or [`Outcome::NotRun`] when the time for all of them was spent before it started.
type Stopped = (usize, Outcome);

/// Where a run stopped at the failed command `failed`, if one failed.
fn at_failure(failed: Option<&Failed>) -> Option<Stopped> {
    failed.map(|failed| (failed.at, Outcome::Failed))
}

/// Where the quick checks stopped: at the one that failed, or where the time ran out.
fn quick_stopped(quick: &run::Quick) -> Option<Stopped> {
    let no_time = quick.stopped_at.map(|at| (at, Outcome::NotRun));
    at_failure(quick.failed.as_ref()).or(no_time)
}

/// How each of `commands` fared when the run `stopped` early (None: it ran them all) and
/// `timed_out` ran out of time: those before the stop passed, those after it didn't run.
fn outcomes(commands: &[String], stopped: Option<Stopped>, timed_out: &[String]) -> Vec<Checked> {
    let (at, there) = stopped.unwrap_or((usize::MAX, Outcome::NotRun));
    commands
        .iter()
        .enumerate()
        .map(|(index, command)| {
            let outcome = match index.cmp(&at) {
                std::cmp::Ordering::Greater => Outcome::NotRun,
                std::cmp::Ordering::Equal => there,
                std::cmp::Ordering::Less if timed_out.contains(command) => Outcome::TimedOut,
                std::cmp::Ordering::Less => Outcome::Passed,
            };
            Checked {
                command: command.clone(),
                outcome,
            }
        })
        .collect()
}

/// The report for the terminal: the structure rules and each check with its result, then the
/// verdict.
pub fn describe(report: &Report) -> String {
    let short = |id: &str| id[..id.len().min(7)].to_string();
    let what = if report.quick {
        "the worktree on"
    } else {
        "commit"
    };
    let mut out = vec![format!(
        "Vasara on {what} {}, by the standard on {} ({})",
        short(&report.commit),
        report.on,
        short(&report.standard)
    )];
    let s = &report.structure;
    let structure = if s.failed > 0 { "failed" } else { "passed" };
    out.push(format!(
        "  {structure:<10}structure ({} rules, {} made worse, {} inherited)",
        s.rules, s.failed, s.inherited
    ));
    for checked in &report.checks {
        let outcome = match checked.outcome {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::TimedOut => "timed out",
            Outcome::NotRun => "not run",
        };
        out.push(format!("  {outcome:<10}{}", checked.command));
    }
    if let Some(command) = &report.repeated {
        out.push(format!(
            "  `{command}` failed once and passed when run again; it may be flaky"
        ));
    }
    out.push(if report.passed {
        "passed".to_string()
    } else {
        "failed".to_string()
    });
    out.join("\n")
}

#[cfg(test)]
mod tests;
