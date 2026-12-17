//! Runs Vasara's checks where the step's agents run ([`crate::sandbox::current`]), a failed one
//! once more ([`judge`]).
//!
//! Used by: `mod`, `detect`.

use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result};

use super::agent::git_identity;
use super::vcs::{Index, Vcs};
use super::{progress, shown_paths};
use crate::sandbox::{Run, Sandbox, Step};

/// Before the checks: rebuild the index when the branch left files hidden behind
/// assume-unchanged or skip-worktree flags that sparse checkout doesn't set. The feedback for
/// the builder when it did (the rebuild dropped any uncommitted edits behind them), and the
/// index as it is now, every flag in it one sparse checkout gives, so Vasara needn't rebuild
/// it again.
pub(super) fn hidden_index_flags(vcs: &dyn Vcs, checked: &str) -> Result<(Option<String>, Index)> {
    let flags = vcs.index()?;
    if !flags.has_flags() {
        return Ok((None, flags));
    }
    vcs.put_back(checked)?;
    let rebuilt = vcs.index()?;
    let hidden = flags.hidden_beside(&rebuilt);
    if hidden.is_empty() {
        return Ok((None, rebuilt));
    }
    let hidden = shown_paths(&hidden);
    progress(&format!(
        "the branch hid {hidden} behind index flags; rebuilt the index, which dropped any \
         uncommitted edits to them"
    ));
    Ok((
        Some(format!(
            "The branch left {hidden} marked assume-unchanged or skip-worktree, which hides files \
         from `git status`, so they were never committed. Before Vasara's checks the index was \
         rebuilt from the last commit, which dropped any uncommitted edits behind those flags. \
         Make those edits again, commit every change, and don't set index flags (`git \
         update-index --assume-unchanged` or `--skip-worktree`)."
        )),
        rebuilt,
    ))
}

/// The programs the checks may run (all the builder's, from `.paja/commands` on `base`), whose
/// folders `bwrap` lets them read.
pub(super) fn builder_programs(repo: &Path, base: &str) -> Result<Vec<String>> {
    let text = super::read_from_base(repo, base, crate::hook::COMMANDS_FILE)?;
    Ok(crate::hook::Commands::parse(text.as_deref())?.builder)
}

/// The first check command that failed in one run of the checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failed {
    /// Where the command is in the checks that ran.
    pub(super) at: usize,
    pub(super) command: String,
    /// What it printed, at most [`PRINTED_MAX`] bytes ([`printed`]).
    pub(super) printed: String,
}

impl Failed {
    /// The failure as the builder is told it.
    pub(super) fn feedback(&self) -> String {
        format!("`{}` failed:\n\n{}", self.command, self.printed)
    }
}

/// The most bytes of the first run's output a repeated check's problem and its reviewers'
/// note carry, so the problem stays whole in the log.
const REPEATED_MAX: usize = 1500;

/// A check command that failed, left the worktree and its commits as they were, and passed
/// when run once more on the same commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repeated {
    pub(super) command: String,
    /// The end of what its first run printed, at most [`REPEATED_MAX`] bytes.
    pub(super) first: String,
}

impl Repeated {
    pub(super) fn of(failed: &Failed) -> Self {
        Self {
            command: failed.command.clone(),
            first: crate::gh::clip_to(&failed.printed, REPEATED_MAX),
        }
    }

    /// The `run.problem` the checks step records for it. Its first line names only the command,
    /// so `paja run --check` sees the same check come back across runs.
    pub(super) fn problem(&self) -> String {
        format!(
            "Vasara's check `{}` failed once and passed when run again on the same commit.\n\
             The end of the first run's output:\n\n{}",
            self.command, self.first
        )
    }
}

/// What one run of check commands left: the first that failed, and what the run changed in the
/// worktree or its commits (`git status --porcelain`), which was put back.
pub(super) struct Ran {
    pub(super) failed: Option<Failed>,
    pub(super) moved: Option<Vec<String>>,
}

impl Ran {
    /// The failure the builder is told: the failed command's, or else the change the run made.
    fn failure(self) -> Option<String> {
        match (self.failed, self.moved) {
            (Some(failed), _) => Some(failed.feedback()),
            (None, Some(changed)) => Some(moved(&changed)),
            (None, None) => None,
        }
    }
}

/// The check commands' verdict on a commit.
pub(super) struct Verdict {
    /// What goes back to the builder; None when the checks passed.
    pub(super) failure: Option<String>,
    /// A command that failed and passed when repeated, whatever the verdict.
    pub(super) repeated: Option<Repeated>,
}

/// Judge a commit by `checks`, each run of them (all, or the failed one and those after it) made
/// by `run` on that same commit. A command that fails in a run that left the worktree and its
/// commits as they were runs once more, and the checks after it go on: the verdict is that
/// second run's. Only one command is repeated, and only once.
pub(super) fn judge(
    checks: &[String],
    mut run: impl FnMut(&[String]) -> Result<Ran>,
) -> Result<Verdict> {
    let failed = match run(checks)? {
        Ran {
            failed: Some(failed),
            moved: None,
        } => failed,
        ran => {
            let failure = ran.failure();
            return Ok(Verdict {
                failure,
                repeated: None,
            });
        }
    };
    progress(&format!(
        "`{}` failed; running it once more on the same commit",
        failed.command
    ));
    let again = run(&checks[failed.at..])?;
    let passed_again = again.failed.as_ref().is_none_or(|f| f.at > 0);
    Ok(Verdict {
        failure: again.failure(),
        repeated: passed_again.then(|| Repeated::of(&failed)),
    })
}

/// Run each check in the environment. Returns the first failure's command and output. The
/// checks run the branch's code, so they get no more credentials than the agent that wrote it.
pub(super) fn run_checks(dir: &Path, checks: &[String]) -> Result<Option<Failed>> {
    // Read before any check runs: later, the branch's code may have changed the configuration.
    let identity = git_identity(dir);
    // Without the sandbox the checks keep the owner's HOME, as agents do: toolchain managers
    // find cargo through it, and credential files there stay reachable.
    run_checks_in(&*crate::sandbox::current(), dir, &identity, checks, |cmd| {
        crate::platform::output_until_stopped(cmd.stdin(std::process::Stdio::null()))
    })
}

/// [`run_checks`] in `sandbox`, each check's command run by `run`, with the owner's git
/// `identity`. The throwaway home the checks share is removed once they are done.
fn run_checks_in(
    sandbox: &dyn Sandbox,
    dir: &Path,
    identity: &[(&str, String)],
    checks: &[String],
    mut run: impl FnMut(&mut Command) -> std::io::Result<Output>,
) -> Result<Option<Failed>> {
    let home = crate::sandbox::scratch_home(sandbox, dir)?;
    let step = Step {
        dir,
        home: &home,
        identity,
    };
    for (at, check) in checks.iter().enumerate() {
        let mut cmd = sandbox.command_for(&step, Run::Script(check))?;
        let output = run(&mut cmd).with_context(|| format!("running check `{check}`"))?;
        if !output.status.success() {
            return Ok(Some(Failed {
                at,
                command: check.clone(),
                printed: printed(&output),
            }));
        }
    }
    Ok(None)
}

/// The most bytes of a failed check's or measure's output its feedback holds.
const PRINTED_MAX: usize = 8000;
const STDOUT_LABEL: &str = "stdout:\n";
const STDERR_LABEL: &str = "\n\nstderr:\n";

/// What a failed check or measure printed, at most [`PRINTED_MAX`] bytes: the end of stdout and
/// the end of stderr, each cut to its own share so that neither pushes the other out (a test
/// runner names the failing test on one and logs on the other), labelled when both have text.
fn printed(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (stdout, stderr) = (stdout.trim(), stderr.trim());
    if stdout.is_empty() || stderr.is_empty() {
        return crate::gh::clip_to(if stdout.is_empty() { stderr } else { stdout }, PRINTED_MAX);
    }
    let budget = PRINTED_MAX - STDOUT_LABEL.len() - STDERR_LABEL.len();
    let (out_share, err_share) = shares(stdout.len(), stderr.len(), budget);
    format!(
        "{STDOUT_LABEL}{}{STDERR_LABEL}{}",
        crate::gh::clip_to(stdout, out_share),
        crate::gh::clip_to(stderr, err_share)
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

/// Run a Huolto axis's `measure command` (a program and its arguments) in `dir` where the checks
/// run, with no more credentials than they get: what it printed on stdout, or an error naming it
/// with the end of its output when it fails.
pub(super) fn run_measure(dir: &Path, command: &[String]) -> Result<String> {
    let identity = git_identity(dir);
    run_measure_in(
        &*crate::sandbox::current(),
        dir,
        &identity,
        command,
        |cmd| crate::platform::output_until_stopped(cmd.stdin(std::process::Stdio::null())),
    )
}

/// [`run_measure`] in `sandbox`, its command run by `run`.
fn run_measure_in(
    sandbox: &dyn Sandbox,
    dir: &Path,
    identity: &[(&str, String)],
    command: &[String],
    run: impl FnOnce(&mut Command) -> std::io::Result<Output>,
) -> Result<String> {
    let home = crate::sandbox::scratch_home(sandbox, dir)?;
    let step = Step {
        dir,
        home: &home,
        identity,
    };
    let shown = command.join(" ");
    let mut cmd = sandbox.command_for(&step, Run::Program(command))?;
    let output = run(&mut cmd).with_context(|| format!("running the measure `{shown}`"))?;
    if !output.status.success() {
        anyhow::bail!(
            "the measure `{shown}` failed; fix it or the axis's `measure` line in .paja/huolto:\n\n{}",
            printed(&output)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The most `git status` lines [`moved`] shows.
const MOVED_SHOWN: usize = 20;

/// Vasara's failure when running the checks changed the worktree or its commits. `changed` is
/// `git status --porcelain` afterwards: naming the files lets the builder find what wrote them
/// (a build that regenerates a tracked file, say) instead of guessing.
pub(super) fn moved(changed: &[String]) -> String {
    let mut text =
        "Running the checks changed the worktree or its commits; the change was put back. \
                    Tests and builds must not write to the source tree or commit."
            .to_string();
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

#[cfg(test)]
mod tests {
    use super::{run_checks_in, run_measure_in};
    use crate::sandbox::{Backend, Run, Sandbox, Step, Why};
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Output};
    use std::sync::Mutex;

    /// A sandbox that starts nothing: it records each command it is asked to make.
    #[derive(Debug, Default)]
    struct Recording {
        asked: Mutex<Vec<Asked>>,
    }

    /// One command a [`Recording`] was asked for: the step's worktree, home and identity, and
    /// the script.
    #[derive(Debug)]
    struct Asked(PathBuf, PathBuf, Vec<String>, String);

    impl Sandbox for Recording {
        fn backend(&self) -> Backend {
            Backend::Sandbox
        }
        fn why(&self) -> Why {
            Why::Set
        }
        fn kept_home(&self) -> Option<PathBuf> {
            Some(PathBuf::from("/inside/home"))
        }
        fn command_for(&self, step: &Step<'_>, run: Run<'_>) -> anyhow::Result<Command> {
            let script = match run {
                Run::Script(script) => script.to_string(),
                Run::Program(program) => program.join(" "),
                Run::Prompted(_) => anyhow::bail!("a check or a measure is no agent: {run:?}"),
            };
            let identity = step.identity.iter().map(|(k, v)| format!("{k}={v}"));
            self.asked.lock().unwrap().push(Asked(
                step.dir.to_path_buf(),
                step.home.path().to_path_buf(),
                identity.collect(),
                script.clone(),
            ));
            Ok(Command::new(format!("recorded-{script}")))
        }
        fn spelled_inside(&self, _path: &Path) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
        fn reaches_host_files(&self) -> bool {
            false
        }
        fn has_transcript(&self, _id: &str) -> bool {
            true
        }
        fn sign_in_hint(&self) -> Option<String> {
            None
        }
    }

    fn exited(code: i32) -> ExitStatus {
        #[cfg(unix)]
        let status = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
        #[cfg(windows)]
        let status =
            std::os::windows::process::ExitStatusExt::from_raw(u32::try_from(code).unwrap());
        status
    }

    #[test]
    fn checks_are_made_by_the_sandbox_and_stop_at_the_first_failure() {
        let sandbox = Recording::default();
        let checks = ["fmt", "clippy", "test"].map(String::from);
        let identity = [("GIT_AUTHOR_NAME", "Ann".to_string())];
        let mut ran = Vec::new();
        let failure = run_checks_in(&sandbox, Path::new("/work"), &identity, &checks, |cmd| {
            let program = cmd.get_program().to_string_lossy().into_owned();
            ran.push(program.clone());
            let failed = program == "recorded-clippy";
            Ok(Output {
                status: exited(i32::from(failed)),
                stdout: if failed {
                    b"a lint".to_vec()
                } else {
                    Vec::new()
                },
                stderr: Vec::new(),
            })
        })
        .unwrap()
        .unwrap();
        assert_eq!(failure.at, 1);
        assert_eq!(failure.feedback(), "`clippy` failed:\n\na lint");
        // `test` is never asked for: the checks stop at the first that fails.
        assert_eq!(ran, ["recorded-fmt", "recorded-clippy"]);
        let asked = sandbox.asked.into_inner().unwrap();
        let scripts: Vec<&str> = asked.iter().map(|a| a.3.as_str()).collect();
        assert_eq!(scripts, ["fmt", "clippy"]);
        for Asked(dir, home, identity, _) in &asked {
            assert_eq!(dir, Path::new("/work"));
            // The home the sandbox keeps, so none was made on the host.
            assert_eq!(home, Path::new("/inside/home"));
            assert_eq!(identity, &["GIT_AUTHOR_NAME=Ann"]);
        }
    }

    #[test]
    fn a_check_that_changes_the_tree_names_what_it_changed() {
        assert!(!super::moved(&[]).contains("git status"));
        let said = super::moved(&["M frontend/src/routeTree.gen.ts".into()]);
        assert!(
            said.contains("    M frontend/src/routeTree.gen.ts\n"),
            "{said}"
        );
        let many: Vec<String> = (0..25).map(|n| format!("?? f{n}")).collect();
        let said = super::moved(&many);
        assert!(
            said.contains("?? f19") && !said.contains("?? f20"),
            "{said}"
        );
        assert!(said.contains("... and 5 more"), "{said}");
    }

    #[test]
    fn a_measure_runs_its_program_where_the_checks_run_and_gives_its_stdout() {
        let sandbox = Recording::default();
        let command = ["count", "--all"].map(String::from);
        let output = |code: i32, stdout: &[u8]| Output {
            status: exited(code),
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
        };
        let printed = run_measure_in(&sandbox, Path::new("/work"), &[], &command, |cmd| {
            assert_eq!(cmd.get_program(), "recorded-count --all");
            Ok(output(0, b"7\n"))
        })
        .unwrap();
        assert_eq!(printed, "7\n");
        let asked = sandbox.asked.into_inner().unwrap();
        assert_eq!(asked[0].0, Path::new("/work"));
        assert_eq!(asked[0].1, Path::new("/inside/home"));
        let failed = run_measure_in(
            &Recording::default(),
            Path::new("/work"),
            &[],
            &command,
            |_| Ok(output(2, b"no such file")),
        )
        .unwrap_err()
        .to_string();
        assert!(
            failed.contains("the measure `count --all` failed"),
            "{failed}"
        );
        assert!(failed.contains(".paja/huolto"), "{failed}");
        let noise = "log line\n".repeat(3000);
        let failed = run_measure_in(
            &Recording::default(),
            Path::new("/work"),
            &[],
            &command,
            |_| {
                Ok(Output {
                    status: exited(1),
                    stdout: b"counted 3 of 7".to_vec(),
                    stderr: noise.clone().into_bytes(),
                })
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            failed.contains("stdout:\ncounted 3 of 7\n\nstderr:\n…"),
            "{failed}"
        );
    }

    /// The feedback of one check, `test`, that fails having printed `stdout` and `stderr`.
    fn failed_with(stdout: &[u8], stderr: &[u8]) -> String {
        let checks = ["test".to_string()];
        run_checks_in(
            &Recording::default(),
            Path::new("/work"),
            &[],
            &checks,
            |_| {
                Ok(Output {
                    status: exited(101),
                    stdout: stdout.to_vec(),
                    stderr: stderr.to_vec(),
                })
            },
        )
        .unwrap()
        .unwrap()
        .feedback()
    }

    #[test]
    fn a_repeated_checks_problem_names_the_command_first_and_keeps_the_end_of_its_output() {
        let failed = super::Failed {
            at: 0,
            command: "cargo test".into(),
            printed: format!("{}timing::waits ... FAILED", "noise\n".repeat(1000)),
        };
        let problem = super::Repeated::of(&failed).problem();
        assert_eq!(
            problem.lines().next(),
            Some(
                "Vasara's check `cargo test` failed once and passed when run again on the same \
                 commit."
            )
        );
        assert!(problem.ends_with("timing::waits ... FAILED"), "{problem}");
        // Whole in the log, which keeps 2000 characters of a problem.
        assert!(problem.chars().count() < 2000, "{}", problem.len());
    }

    /// The most bytes of output the feedback holds, after its `` `test` failed:`` line.
    const MAX: usize = 8000;
    const HEAD: &str = "`test` failed:\n\n";

    #[test]
    fn a_noisy_stderr_never_pushes_the_failing_test_out() {
        let mut stdout = "running 900 tests\n".repeat(400);
        stdout.push_str("---- jono::tests::claims_win stdout ----\npanicked at 'boom'\n");
        let mut stderr = "paja: building round 1\n".repeat(900);
        stderr.push_str("error: test failed, to rerun pass `--lib`");
        assert!(stderr.len() > 20_000);
        let said = failed_with(stdout.as_bytes(), stderr.as_bytes());
        assert!(said.contains("jono::tests::claims_win"), "{said}");
        assert!(said.contains("panicked at 'boom'"), "{said}");
        assert!(said.ends_with("error: test failed, to rerun pass `--lib`"));
        assert!(said.contains("stdout:\n…") && said.contains("\n\nstderr:\n…"));
        assert!(said.len() - HEAD.len() <= MAX, "{}", said.len());
    }

    #[test]
    fn a_quiet_stream_leaves_its_share_to_the_other() {
        let stderr = "x".repeat(20_000);
        let said = failed_with(b"test a ... FAILED", stderr.as_bytes());
        assert!(said.contains("stdout:\ntest a ... FAILED\n\nstderr:\n…"));
        assert_eq!(said.len() - HEAD.len(), MAX);
    }

    #[test]
    fn one_stream_alone_gets_the_whole_budget_unlabelled() {
        let text = "y".repeat(20_000);
        for said in [
            failed_with(text.as_bytes(), b""),
            failed_with(b"  \n", text.as_bytes()),
        ] {
            let printed = said.strip_prefix(HEAD).unwrap();
            assert!(printed.starts_with('…') && !printed.contains("stdout"));
            assert_eq!(printed.len(), MAX);
        }
        assert_eq!(failed_with(b"", b"short\n"), format!("{HEAD}short"));
    }

    #[test]
    fn the_cut_never_splits_a_character() {
        // Two- and three-byte characters on both streams, whatever byte each cut falls on.
        for pad in 0..3 {
            let stdout = format!("{}{}", "a".repeat(pad), "ä€".repeat(3000));
            let stderr = format!("{}{}", "b".repeat(pad), "€ö".repeat(3000));
            let said = failed_with(stdout.as_bytes(), stderr.as_bytes());
            assert!(!said.contains('\u{FFFD}'), "{said}");
            assert!(said.ends_with("€ö") && said.contains("ä€\n\nstderr:\n…"));
            assert!(said.len() - HEAD.len() <= MAX);
        }
    }

    #[test]
    fn checks_that_all_pass_report_nothing() {
        let sandbox = Recording::default();
        let checks = ["fmt".to_string()];
        let passed = run_checks_in(&sandbox, Path::new("/work"), &[], &checks, |_| {
            Ok(Output {
                status: exited(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        })
        .unwrap();
        assert_eq!(passed, None);
        assert_eq!(sandbox.asked.into_inner().unwrap().len(), 1);
    }
}
