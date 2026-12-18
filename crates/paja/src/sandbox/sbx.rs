//! Docker Sandboxes: a repository's long-lived `sbx` sandbox, where its agents and checks run, its
//! start, its setup and the commands that run in it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

use super::{
    draining_stdin, env_of, in_sandbox_path, keep_stdin, probe_fix, redirect_from, script_hash,
    setup_root, transcript_script, worktree, wrap, Backend, Choice, Disk, Run, Sandbox, Step,
    StepEnd, Why, PROGRAM_VAR, SCRATCH, SETUP_FILE, SETUP_MARKER, SETUP_TAIL_LINES, SETUP_USER,
    TOOLCHAIN_CHECK, WORKTREE_GITDIR_VAR, WORKTREE_ROOT_VAR,
};

#[derive(Clone, Debug)]
pub(super) struct Sbx {
    pub(super) program: String,
    pub(super) name: String,
    pub(super) why: Why,
}

impl Sandbox for Sbx {
    fn backend(&self) -> Backend {
        Backend::Sandbox
    }

    fn why(&self) -> Why {
        self.why
    }

    fn kept_home(&self) -> Option<PathBuf> {
        Some(PathBuf::from(SCRATCH))
    }

    /// The step's command in the sandbox, with the throwaway variables the host's
    /// [`super::without_credentials`] gives code there, and nothing else.
    fn command_for(&self, step: &Step<'_>, run: Run<'_>) -> Result<Command> {
        let mut vars = crate::platform::command("env");
        super::without_credentials(&mut vars, step.home.path(), step.identity.to_vec());
        let env = env_of(&vars);
        match run {
            Run::Program(argv) => self.command(step.dir, &env, argv),
            Run::Prompted(argv) => {
                let mut cmd = self.command(step.dir, &env, &draining_stdin(argv))?;
                // `sbx exec` passes stdin through only when asked to, and the program it runs
                // reads all of it before the agent starts (see `draining_stdin`).
                keep_stdin(&mut cmd);
                Ok(cmd)
            }
            Run::Script(script) => self.command(
                step.dir,
                &env,
                &["sh".to_string(), "-c".to_string(), script.to_string()],
            ),
        }
    }

    fn spelled_inside(&self, path: &Path) -> Result<Option<String>> {
        in_sandbox_path(path).map(Some)
    }

    fn reaches_host_files(&self) -> bool {
        false
    }

    /// Whether Claude Code's transcript of session `id` is in the sandbox's home, which a resume
    /// needs. Only a plain id (letters, digits, `-`) is looked for; anything else says no.
    fn has_transcript(&self, id: &str) -> bool {
        id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && self.exec_ok(&transcript_script(id)).is_ok()
    }

    fn sign_in_hint(&self) -> Option<String> {
        Some(format!(
            "Claude Code inside the sandbox is not signed in. Sign in once: run `{} exec -it {} \
             claude`, type `/login` and follow the prompts, then answer this with \
             `paja work answer <number> \"signed in\"`",
            self.program, self.name
        ))
    }

    /// Ends every process in the sandbox that carries `cmd`'s step tag ([`worktree::end_step`]),
    /// also ones handed over to the sandbox's first process; no other step's.
    fn step_end(&self, cmd: &Command) -> StepEnd {
        let prefix = format!("{}=", worktree::STEP_VAR);
        let tag = cmd
            .get_args()
            .filter_map(|arg| arg.to_str()?.strip_prefix(&prefix).map(String::from))
            .next();
        let sbx = self.clone();
        StepEnd(tag.map(|tag| -> Box<dyn FnOnce() + Send> {
            Box::new(move || {
                let _ = sbx.exec_ok(&worktree::end_step(&tag));
            })
        }))
    }

    fn disk(&self) -> Option<Disk> {
        let out = self
            .exec_output(None, None, &worktree::disk_script())
            .ok()?;
        worktree::disk(&String::from_utf8_lossy(&out.stdout))
    }

    fn free_space(&self) -> Option<u64> {
        let out = self.exec_output(None, None, worktree::FREE_SCRIPT).ok()?;
        worktree::disk(&String::from_utf8_lossy(&out.stdout)).map(|disk| disk.free)
    }

    fn prune(&self) {
        let _ = self.exec_ok(worktree::PRUNE_TARGETS);
        let _ = self.exec_ok(worktree::PRUNE_TMP);
    }

    fn worktree_removed(&self, dir: &Path) {
        if let Ok(root) = in_sandbox_path(dir) {
            let _ = self.exec_ok(&worktree::remove_build(&worktree::target_key(&root)));
        }
    }
}

mod name;

/// Package registries and toolchain download hosts that `sbx`'s own allow list leaves out
/// (it names `nuget.org`, `dot.net`, `maven.org`, `rubygems.org` and `hex.pm` without their
/// subdomains), so .NET, Java, Ruby and Elixir projects can restore and install in the
/// sandbox. Allowed for each of Paja's sandboxes only, never for every sandbox on the machine.
pub(crate) const REGISTRIES: &[&str] = &[
    "api.nuget.org",
    "globalcdn.nuget.org",
    "builds.dotnet.microsoft.com",
    "ci.dot.net",
    "repo1.maven.org",
    "api.adoptium.net",
    "index.rubygems.org",
    "repo.hex.pm",
    "builds.hex.pm",
];

/// A `.paja/setup` that ran in the sandbox and exited non-zero. Other errors starting a sandbox
/// (it won't create, a mount is missing) are not this.
#[derive(Debug)]
pub struct SetupFailed {
    /// The exit status and the end of the script's output.
    pub output: String,
    /// What to do about it on a project's default branch.
    fix: String,
}

impl std::fmt::Display for SetupFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n{}", self.output, self.fix)
    }
}

impl std::error::Error for SetupFailed {}

/// Start (or reuse) the sandbox of `program` for the repository whose git data is `git_dir`
/// ([`name::choose`]), with `mounts` reachable inside it: an error, never a silent fallback,
/// when it can't start. `setup` is the project's `.paja/setup` from the default branch; without
/// it the sandbox gets the Rust toolchain.
pub(super) fn start(
    choice: &Choice,
    mounts: &[PathBuf],
    setup: Option<&str>,
    git_dir: &Path,
) -> Result<Sbx> {
    let sbx = named(choice, mounts, git_dir)?;
    if sbx.exec_ok("true").is_err() {
        sbx.create(mounts)?;
    }
    // A sandbox that was already there may have been made for another factory home or another
    // set of mounts; agents would then fail later on a raw `-w` error.
    for mount in mounts {
        if sbx.exec_in(mount, "true").is_err() {
            bail!(
                "the sandbox `{name}` exists but `{}` is not mounted in it (it was made for \
                 another factory home or repository); remove it with `{} rm {name}` and run \
                 again, and Paja creates it with the right mounts",
                mount.display(),
                sbx.program,
                name = sbx.name
            );
        }
    }
    // Build directories of removed worktrees would otherwise fill the sandbox's disk.
    let _ = sbx.exec_ok(worktree::PRUNE_TARGETS);
    // Before the setup, which downloads from them.
    sbx.allow_registries();
    if let Some(script) = setup {
        sbx.run_setup(script)?;
    } else if sbx.exec_ok(TOOLCHAIN_CHECK).is_err() {
        sbx.exec_as(Some("root"), &setup_root())
            .and_then(|()| sbx.exec_as(None, SETUP_USER))
            .with_context(|| {
                format!(
                    "setting up Rust and a C toolchain in the sandbox `{}` failed; run \
                 `{} exec -it {} sh` and install `cc`, `cargo` and `rustfmt` there",
                    sbx.name, sbx.program, sbx.name
                )
            })?;
        sbx.exec_ok(TOOLCHAIN_CHECK).with_context(|| {
            format!(
                "the sandbox `{}` still has no Rust or C toolchain after setup; run \
                 `{} exec -it {} sh` and install `cc`, `cargo` and `rustfmt` there",
                sbx.name, sbx.program, sbx.name
            )
        })?;
    }
    Ok(sbx)
}

/// The repository's sandbox as [`start`] names it ([`name::choose`]), whether or not it is there.
fn named(choice: &Choice, mounts: &[PathBuf], git_dir: &Path) -> Result<Sbx> {
    let program = choice
        .program
        .as_deref()
        .context("no sandbox program was chosen")?;
    let listed = crate::platform::command(program)
        .args(["ls", "--json"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    let shared = Sbx {
        program: program.to_string(),
        why: choice.why,
        name: super::NAME.to_string(),
    };
    let probe = || {
        shared.exec_ok("true").is_ok() && mounts.iter().all(|m| shared.exec_in(m, "true").is_ok())
    };
    Ok(Sbx {
        name: name::choose(listed.as_deref(), mounts, git_dir, probe),
        ..shared.clone()
    })
}

/// The sandbox [`start`] would use, when it is already there and runs commands; it is never
/// created, set up or pruned here.
pub(super) fn running(choice: &Choice, mounts: &[PathBuf], git_dir: &Path) -> Option<Sbx> {
    let sbx = named(choice, mounts, git_dir).ok()?;
    sbx.exec_ok("true").is_ok().then_some(sbx)
}

impl Sbx {
    /// Allow [`REGISTRIES`] for this sandbox alone (`sbx policy allow network --sandbox`), on
    /// every start: `sbx` says a host already allowed is covered and adds nothing, applies a new
    /// rule to a running sandbox at once, and removes the rules with the sandbox, so its policy
    /// is the only record. A failure is only said: the projects that need none of them still
    /// run, and the next start tries again.
    fn allow_registries(&self) {
        let hosts = REGISTRIES.join(",");
        let allowed = crate::platform::command(&self.program)
            .args([
                "policy",
                "allow",
                "network",
                "--sandbox",
                &self.name,
                &hosts,
            ])
            .stdin(Stdio::null())
            .output();
        match allowed {
            Ok(out) if out.status.success() => {}
            failed => {
                let why = match failed {
                    Ok(out) => said(&out),
                    Err(err) => err.to_string(),
                };
                eprintln!(
                    "paja: allowing package registries in the sandbox `{name}` failed ({why}); \
                     a project that restores from them (NuGet, Maven Central, RubyGems, Hex) \
                     can't restore there until you run `{program} policy allow network --sandbox \
                     {name} {hosts}`",
                    name = self.name,
                    program = self.program
                );
            }
        }
    }

    /// Create the sandbox with `mounts`, and check it runs commands.
    fn create(&self, mounts: &[PathBuf]) -> Result<()> {
        let mut create = crate::platform::command(&self.program);
        create
            .args(["create", "--name", &self.name, "claude"])
            .args(mounts);
        let out = create
            .stdin(Stdio::null())
            .output()
            .with_context(|| self.unavailable())?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("already exists") {
                bail!(
                    "the sandbox `{name}` already exists but its mounts don't match this run (a \
                     removed factory home or directory?): {}; remove it with `{} rm {name}` and \
                     run again",
                    stderr.trim(),
                    self.program,
                    name = self.name
                );
            }
            bail!(
                "creating the sandbox with `{} create --name {} claude ...` failed: {}; {}",
                self.program,
                self.name,
                String::from_utf8_lossy(&out.stderr).trim(),
                self.fix()
            );
        }
        self.exec_ok("true").with_context(|| {
            format!(
                "the sandbox `{}` was created but won't run commands; {}",
                self.name,
                self.fix()
            )
        })
    }

    fn unavailable(&self) -> String {
        let named = match self.why {
            Why::Detected => "found on PATH".to_string(),
            _ => format!("{PROGRAM_VAR} names it"),
        };
        format!("running `{}` ({named}): {}", self.program, self.fix())
    }

    fn fix(&self) -> String {
        if self.why == Why::Detected {
            return probe_fix(&self.program);
        }
        format!(
            "install Docker Sandboxes (`sbx`), start Docker Desktop and sign in to Docker, or set \
             {PROGRAM_VAR}=off to run agents behind the deny-list hook only"
        )
    }

    /// The command that runs `argv` in the sandbox, in `dir`, with exactly `env` set, plus
    /// [`worktree::TARGET_VAR`], which the wrapper turns into `CARGO_TARGET_DIR`, and the step's tag ([`worktree::STEP_VAR`]). The
    /// sandbox does not inherit the host's environment, so nothing else reaches it.
    pub(super) fn command(
        &self,
        dir: &Path,
        env: &[(String, String)],
        argv: &[String],
    ) -> Result<Command> {
        let mut cmd = crate::platform::command(&self.program);
        let root = in_sandbox_path(dir)?;
        cmd.arg("exec").arg("-w").arg(&root);
        for (key, value) in env {
            cmd.arg("-e").arg(format!("{key}={value}"));
        }
        let key = worktree::target_key(&root);
        cmd.arg("-e").arg(format!(
            "{}={}",
            worktree::STEP_VAR,
            worktree::step_tag(&key)
        ));
        cmd.arg("-e").arg(format!("{}={key}", worktree::TARGET_VAR));
        // A worktree's `.git` file holds a host path the sandbox can't resolve; the shim
        // gives git the sandbox's spelling of it.
        if let Ok(dot_git) = std::fs::read_to_string(dir.join(".git")) {
            if let Some((root, gitdir)) = redirect_from(&root, &dot_git)? {
                cmd.arg("-e").arg(format!("{WORKTREE_ROOT_VAR}={root}"));
                cmd.arg("-e").arg(format!("{WORKTREE_GITDIR_VAR}={gitdir}"));
            }
        }
        cmd.arg(&self.name)
            .args(["--", "sh", "-c", &wrap(), "sh"])
            .args(argv);
        Ok(cmd)
    }

    fn exec_ok(&self, script: &str) -> Result<()> {
        self.exec_as(None, script)
    }

    /// Run `script` in the sandbox, in `dir`.
    fn exec_in(&self, dir: &Path, script: &str) -> Result<()> {
        self.exec_run(Some(dir), None, script)
    }

    /// Run `script` in the sandbox as `user` (the sandbox's default user when `None`).
    fn exec_as(&self, user: Option<&str>, script: &str) -> Result<()> {
        self.exec_run(None, user, script)
    }

    /// Run the project's `.paja/setup` once as the sandbox user, again only when it changed.
    /// A C toolchain, `curl` and `git` come first when the sandbox lacks them, since the user
    /// can't install packages. A failing script is an error carrying the end of its output.
    fn run_setup(&self, script: &str) -> Result<()> {
        let hash = script_hash(script);
        let marker = format!("[ \"$(cat \"{SETUP_MARKER}\" 2>/dev/null)\" = \"{hash}\" ]");
        if self.exec_ok(&marker).is_ok() {
            return Ok(());
        }
        let fix = format!(
            "fix `.paja/setup` on the default branch and run again; to look around, run `{} exec \
             -it {} sh`",
            self.program, self.name
        );
        let base = "command -v cc >/dev/null 2>&1 && command -v curl >/dev/null 2>&1";
        if self.exec_ok(base).is_err() {
            self.exec_as(Some("root"), &setup_root()).with_context(|| {
                format!("installing a C toolchain in the sandbox `{}`", self.name)
            })?;
        }
        eprintln!(
            "running {SETUP_FILE} in the sandbox `{}` (a first run can take minutes)",
            self.name
        );
        // Stderr goes into stdout inside the sandbox, so the tail keeps the order they came in.
        // Same line, so the script's line numbers are unchanged.
        let out = self.exec_output(None, None, &format!("exec 2>&1; {script}"))?;
        if !out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let lines: Vec<&str> = text.lines().collect();
            let tail = lines[lines.len().saturating_sub(SETUP_TAIL_LINES)..].join("\n");
            return Err(anyhow::Error::new(SetupFailed {
                output: format!(
                    "`.paja/setup` failed in the sandbox `{}` ({}); its last output:\n{}",
                    self.name, out.status, tail
                ),
                fix,
            }));
        }
        self.exec_ok(&format!("printf '%s\\n' \"{hash}\" > \"{SETUP_MARKER}\""))
            .with_context(|| {
                format!(
                    "`.paja/setup` ran but the sandbox `{}` won't record it; {}",
                    self.name,
                    self.fix()
                )
            })
    }

    fn exec_run(&self, dir: Option<&Path>, user: Option<&str>, script: &str) -> Result<()> {
        let out = self.exec_output(dir, user, script)?;
        if !out.status.success() {
            bail!(
                "`{} exec` failed: {}",
                self.program,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    fn exec_output(
        &self,
        dir: Option<&Path>,
        user: Option<&str>,
        script: &str,
    ) -> Result<std::process::Output> {
        let mut cmd = crate::platform::command(&self.program);
        cmd.arg("exec")
            .arg("-w")
            .arg(in_sandbox_path(dir.unwrap_or(Path::new("/")))?);
        if let Some(user) = user {
            cmd.args(["-u", user]);
        }
        cmd.arg(&self.name)
            .args(["--", "sh", "-c", &wrap(), "sh", "sh", "-c", script]);
        let out = cmd
            .stdin(Stdio::null())
            .output()
            .with_context(|| self.unavailable())?;
        Ok(out)
    }
}

/// What a finished `sbx` command said: its stderr, else its stdout, else its exit status.
fn said(out: &std::process::Output) -> String {
    [&out.stderr, &out.stdout]
        .iter()
        .map(|text| String::from_utf8_lossy(text).trim().to_string())
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| out.status.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_allowed_registry_is_named_where_the_person_reads_about_it() {
        let safety = include_str!("../../../../docs/safety.md");
        for host in super::REGISTRIES {
            assert!(safety.contains(&format!("`{host}`")), "{host}");
        }
    }

    /// The guard `step_end` gives for a command `command` made ends that very step: dropped, it
    /// runs the kill script in the sandbox with the tag the command carries, and only then.
    #[cfg(unix)]
    #[test]
    fn a_step_s_end_runs_the_kill_script_for_the_tag_its_command_carries() {
        use super::super::{worktree, Sandbox};
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sbx.log");
        let program = dir.path().join("sbx");
        std::fs::write(
            &program,
            format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sbx = super::Sbx {
            program: program.to_string_lossy().into_owned(),
            name: "paja".into(),
            why: super::Why::Set,
        };
        let cmd = sbx.command(dir.path(), &[], &["true".to_string()]).unwrap();
        let prefix = format!("{}=", worktree::STEP_VAR);
        let tag = cmd
            .get_args()
            .find_map(|a| a.to_str()?.strip_prefix(&prefix).map(String::from))
            .expect("the command carries a step tag");
        // Another command's step, which must not be ended.
        let other = sbx.command(dir.path(), &[], &["true".to_string()]).unwrap();
        let other_tag = other
            .get_args()
            .find_map(|a| a.to_str()?.strip_prefix(&prefix).map(String::from))
            .unwrap();
        let ended = sbx.step_end(&cmd);
        assert!(
            !log.exists(),
            "the step was ended before its guard was dropped"
        );
        drop(ended);
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(logged.starts_with("exec "), "{logged}");
        assert!(logged.contains(&worktree::end_step(&tag)), "{logged}");
        assert!(!logged.contains(&other_tag), "{logged}");
    }
}
