//! Running a repository's check commands: in their order, stopping at the first that fails,
//! with what it printed clipped ([`run_each`]); the one repeat of a failed command and the rule
//! that a run which changed the checkout fails ([`judge`]); and the quick checks, where a
//! command out of time counts as passed ([`run_quick`]). Where a command runs is the caller's
//! ([`Shell`]), so this decides and starts nothing.

use std::process::Output;

use anyhow::{Context, Result};

/// Where a check command runs: "run this command here". `leima check` runs it directly in the
/// checkout; Mestari runs it in its sandbox.
pub trait Shell {
    /// Run `command`, one line of the checks, in the checkout with its stdin empty.
    fn run(&mut self, command: &str) -> Result<Ended>;
}

/// How one command ended.
#[derive(Debug)]
pub enum Ended {
    /// It ran to its end.
    Exited(Output),
    /// It was still going at its time limit, and was ended: what it printed by then.
    TimedOut(Output),
    /// It never started: the time for all the checks was spent.
    NoTimeLeft,
}

/// The first check command that failed in one run of the checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Where the command is in the checks that ran.
    pub at: usize,
    pub command: String,
    /// What it printed, at most [`PRINTED_MAX`] bytes ([`printed`]).
    pub printed: String,
}

impl Failed {
    /// The failure as the builder is told it.
    pub fn feedback(&self) -> String {
        format!("`{}` failed:\n\n{}", self.command, self.printed)
    }
}

/// Run `commands` with `shell` in their order, up to the first that fails, which is returned.
/// A command out of time, or never started for want of time, fails.
pub fn run_each(shell: &mut dyn Shell, commands: &[String]) -> Result<Option<Failed>> {
    for (at, command) in commands.iter().enumerate() {
        let ended = shell
            .run(command)
            .with_context(|| format!("running check `{command}`"))?;
        let printed = match ended {
            Ended::Exited(output) if output.status.success() => continue,
            Ended::Exited(output) => printed(&output),
            Ended::TimedOut(output) => format!(
                "It ran out of time and was ended. What it printed by then:\n\n{}",
                printed(&output)
            ),
            Ended::NoTimeLeft => "It never started: the time for the checks was spent.".into(),
        };
        let command = command.clone();
        return Ok(Some(Failed {
            at,
            command,
            printed,
        }));
    }
    Ok(None)
}

/// What the quick checks found: the first that failed, and those that ran out of time, which
/// count as passed since the full checks judge the commit anyway.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Quick {
    pub(super) failed: Option<Failed>,
    pub(super) timed_out: Vec<String>,
    /// Where the run stopped for want of time: that command and those after it never started.
    pub(super) stopped_at: Option<usize>,
}

/// Run the quick checks `commands` with `shell` in their order, up to the first that fails. One
/// out of time is noted and the next runs; once the time for all is spent, the rest don't.
pub(super) fn run_quick(shell: &mut dyn Shell, commands: &[String]) -> Result<Quick> {
    let mut quick = Quick::default();
    for (at, command) in commands.iter().enumerate() {
        let ended = shell
            .run(command)
            .with_context(|| format!("running quick check `{command}`"))?;
        match ended {
            Ended::Exited(output) if output.status.success() => {}
            Ended::Exited(output) => {
                quick.failed = Some(Failed {
                    at,
                    command: command.clone(),
                    printed: printed(&output),
                });
                break;
            }
            Ended::TimedOut(_) => quick.timed_out.push(command.clone()),
            Ended::NoTimeLeft => {
                quick.stopped_at = Some(at);
                break;
            }
        }
    }
    Ok(quick)
}

/// What one run of check commands left: the first that failed, and what the run changed in the
/// checkout or its commits (`git status --porcelain` lines), when it changed anything.
#[derive(Debug, Default)]
pub struct Ran {
    pub failed: Option<Failed>,
    pub moved: Option<Vec<String>>,
}

/// The check commands' verdict on a commit.
#[derive(Debug, Default)]
pub struct Verdict {
    /// The command that failed in the run that decided, its place among all the checks.
    pub failed: Option<Failed>,
    /// What the run that decided changed in the checkout, which fails it.
    pub moved: Option<Vec<String>>,
    /// A command that failed and passed when repeated, whatever the verdict.
    pub repeated: Option<Failed>,
}

impl Verdict {
    /// The failure the builder is told: the failed command's, or else the change the run made.
    /// None when the checks passed.
    pub fn failure(&self, put_back: bool) -> Option<String> {
        match (&self.failed, &self.moved) {
            (Some(failed), _) => Some(failed.feedback()),
            (None, Some(changed)) => Some(moved(changed, put_back)),
            (None, None) => None,
        }
    }
}

/// Judge a commit by `checks`, each run of them (all, or the failed one and those after it) made
/// by `run` on that same commit. A command that fails in a run that left the checkout and its
/// commits as they were runs once more, and the checks after it go on: the verdict is that
/// second run's. Only one command is repeated, and only once.
pub fn judge(checks: &[String], mut run: impl FnMut(&[String]) -> Result<Ran>) -> Result<Verdict> {
    let first = match run(checks)? {
        Ran {
            failed: Some(failed),
            moved: None,
        } => failed,
        Ran { failed, moved } => {
            return Ok(Verdict {
                failed,
                moved,
                repeated: None,
            })
        }
    };
    let again = run(&checks[first.at..])?;
    let passed_again = again.failed.as_ref().is_none_or(|f| f.at > 0);
    let failed = again.failed.map(|failed| Failed {
        at: first.at + failed.at,
        ..failed
    });
    Ok(Verdict {
        failed,
        moved: again.moved,
        repeated: passed_again.then_some(first),
    })
}

/// The most `git status` lines [`moved`] shows.
const MOVED_SHOWN: usize = 20;

/// The failure when running the checks changed the checkout or its commits. `changed` is `git
/// status --porcelain` afterwards: naming the files lets the builder find what wrote them (a
/// build that regenerates a tracked file, say) instead of guessing. `put_back` says whether the
/// caller undid the change.
fn moved(changed: &[String], put_back: bool) -> String {
    let undone = if put_back {
        "; the change was put back"
    } else {
        ""
    };
    let mut text = format!(
        "Running the checks changed the worktree or its commits{undone}. Tests and builds must \
         not write to the source tree or commit."
    );
    if changed.is_empty() {
        return text;
    }
    text.push_str(
        " What the checks left changed (`git status --porcelain`; git-ignored files don't count):\n\n",
    );
    for line in changed.iter().take(MOVED_SHOWN) {
        text.push_str(&format!("    {line}\n"));
    }
    if changed.len() > MOVED_SHOWN {
        text.push_str(&format!(
            "    ... and {} more\n",
            changed.len() - MOVED_SHOWN
        ));
    }
    text.push_str(
        "\nA tracked file a check regenerates (generated code, a lockfile) must be committed as the \
         check writes it, or the check must write it outside the tree.",
    );
    text
}

/// The most bytes of a failed check's or measure's output its feedback holds.
const PRINTED_MAX: usize = 8000;
const STDOUT_LABEL: &str = "stdout:\n";
const STDERR_LABEL: &str = "\n\nstderr:\n";

/// What a failed check or measure printed, at most [`PRINTED_MAX`] bytes: the end of stdout and
/// the end of stderr, each cut to its own share so that neither pushes the other out (a test
/// runner names the failing test on one and logs on the other), labelled when both have text.
pub fn printed(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (stdout, stderr) = (stdout.trim(), stderr.trim());
    if stdout.is_empty() || stderr.is_empty() {
        return clip_to(if stdout.is_empty() { stderr } else { stdout }, PRINTED_MAX);
    }
    let budget = PRINTED_MAX - STDOUT_LABEL.len() - STDERR_LABEL.len();
    let (out_share, err_share) = shares(stdout.len(), stderr.len(), budget);
    format!(
        "{STDOUT_LABEL}{}{STDERR_LABEL}{}",
        clip_to(stdout, out_share),
        clip_to(stderr, err_share)
    )
}

/// How many of `budget` bytes go to each of two texts `a` and `b` bytes long: half each, and
/// what one needs less than its half goes to the other.
fn shares(a: usize, b: usize, budget: usize) -> (usize, usize) {
    let half = budget / 2;
    if a <= half {
        (a, budget - a)
    } else if b <= half {
        (budget - b, b)
    } else {
        (half, budget - half)
    }
}

/// `text`, or an ellipsis and as much of its end as fits when it is longer than `max` bytes:
/// never more than `max` bytes, and never a split character.
pub fn clip_to(text: &str, max: usize) -> String {
    const ELLIPSIS: &str = "…";
    if text.len() <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(ELLIPSIS.len());
    let mut cut = text.len().saturating_sub(keep);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    format!("{ELLIPSIS}{}", &text[cut..])
}

#[cfg(test)]
mod tests;
