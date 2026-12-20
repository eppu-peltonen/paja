//! Runs Vasara's checks where the step's agents run ([`crate::sandbox::current`]), a failed one
//! once more ([`judge`]). The running and the verdict are Leima's ([`leima::check`]); the
//! sandbox each command runs in is Mestari's ([`InSandbox`]).
//!
//! Used by: `mod`, `detect`.

use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result};
use leima::check::{Ended, Shell};
pub(super) use leima::check::{Failed, Ran};

use super::agent::git_identity;
use super::vcs::{Index, Vcs};
use super::{progress, shown_paths};
pub(super) use crate::run::Repeated;
use crate::sandbox::{Run, Sandbox, ScratchHome, Step};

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

/// The programs the checks may run (all the builder's, from the standard's commands on `base`), whose
/// folders `bwrap` lets them read.
pub(super) fn builder_programs(repo: &Path, base: &str) -> Result<Vec<String>> {
    Ok(leima::kaava::read(repo, base, base)?.commands.builder)
}

/// The most bytes of the first run's output a repeated check's problem and its reviewers'
/// note carry, so the problem stays whole in the log.
const REPEATED_MAX: usize = 1500;

/// `failed` as a check that passed when run once more: the end of its output, at most
/// [`REPEATED_MAX`] bytes.
fn repeated(failed: &Failed) -> Repeated {
    Repeated {
        command: failed.command.clone(),
        first: crate::gh::clip_to(&failed.printed, REPEATED_MAX),
    }
}

/// The `run.problem` the checks step records for a check that passed when repeated. Its first
/// line names only the command, so `paja run --check` sees the same check come back across runs.
pub(super) fn problem(repeated: &Repeated) -> String {
    format!(
        "Vasara's check `{}` failed once and passed when run again on the same commit.\n\
         The end of the first run's output:\n\n{}",
        repeated.command, repeated.first
    )
}

/// The check commands' verdict on a commit.
pub(super) struct Verdict {
    /// What goes back to the builder; None when the checks passed.
    pub(super) failure: Option<String>,
    /// A command that failed and passed when repeated, whatever the verdict.
    pub(super) repeated: Option<Repeated>,
}

/// Judge a commit by `checks`, each run of them made by `run` on that same commit, which puts
/// back what a run changed ([`leima::check::judge`]: a failed command runs once more).
pub(super) fn judge(
    checks: &[String],
    mut run: impl FnMut(&[String]) -> Result<Ran>,
) -> Result<Verdict> {
    let mut runs = 0;
    let verdict = leima::check::judge(checks, |part| {
        if runs > 0 {
            progress(&format!(
                "`{}` failed; running it once more on the same commit",
                part[0]
            ));
        }
        runs += 1;
        run(part)
    })?;
    Ok(Verdict {
        failure: verdict.failure(true),
        repeated: verdict.repeated.as_ref().map(repeated),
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
pub(super) fn run_checks_in(
    sandbox: &dyn Sandbox,
    dir: &Path,
    identity: &[(&str, String)],
    checks: &[String],
    mut run: impl FnMut(&mut Command) -> std::io::Result<Output>,
) -> Result<Option<Failed>> {
    let mut shell = InSandbox::new(sandbox, dir, identity, |cmd| run(cmd).map(Ended::Exited))?;
    leima::check::run_each(&mut shell, checks)
}

/// Where Vasara's checks run: each command made by `sandbox` for the worktree `dir`, with a
/// throwaway home they share and the owner's git `identity`, and run by `run`.
pub(in crate::mestari) struct InSandbox<'a, F> {
    sandbox: &'a dyn Sandbox,
    dir: &'a Path,
    home: ScratchHome,
    identity: &'a [(&'a str, String)],
    run: F,
}

impl<'a, F: FnMut(&mut Command) -> std::io::Result<Ended>> InSandbox<'a, F> {
    pub(in crate::mestari) fn new(
        sandbox: &'a dyn Sandbox,
        dir: &'a Path,
        identity: &'a [(&'a str, String)],
        run: F,
    ) -> Result<Self> {
        let home = crate::sandbox::scratch_home(sandbox, dir)?;
        Ok(InSandbox {
            sandbox,
            dir,
            home,
            identity,
            run,
        })
    }
}

impl<F: FnMut(&mut Command) -> std::io::Result<Ended>> Shell for InSandbox<'_, F> {
    fn run(&mut self, check: &str) -> Result<Ended> {
        let step = Step {
            dir: self.dir,
            home: &self.home,
            identity: self.identity,
        };
        let mut cmd = self.sandbox.command_for(&step, Run::Script(check))?;
        let _ended = self.sandbox.step_end(&cmd);
        Ok((self.run)(&mut cmd)?)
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
    let _ended = sandbox.step_end(&cmd);
    let output = run(&mut cmd).with_context(|| format!("running the measure `{shown}`"))?;
    if !output.status.success() {
        anyhow::bail!(
            "the measure `{shown}` failed; fix it or the axis's `measure` line in .paja/huolto:\n\n{}",
            leima::check::printed(&output)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
        let problem = super::problem(&super::repeated(&failed));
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
