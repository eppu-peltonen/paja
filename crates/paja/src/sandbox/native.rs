//! `bwrap` (bubblewrap, Linux): Vasara's checks run on the host, confined by the kernel, with no
//! Docker and no daemon. A check sees the system and the toolchain read-only, its worktree and
//! the repository's git directory writable, and an empty home and `/tmp` that go when it ends:
//! nothing else of the person's home, and none of Paja's. The network stays on.
//!
//! Agents still run on the host, under the deny-list hook: Claude Code needs the person's
//! sign-in. So this backend still counts as reaching the person's files.
//!
//! Everything Paja assumes about `bwrap` is in this file: the options it is given below, that
//! `bwrap <profile> -- true` succeeds where it works, and that it passes its own environment to
//! the program it runs. Off Linux it is never chosen ([`program`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};

use super::host::Host;
use super::{Backend, Choice, Run, Sandbox, Step, Why, PROBE_LIMIT};

/// The environment variable that names the `bwrap` program, or is `off` never to use one.
pub const PROGRAM_VAR: &str = "PAJA_BWRAP";

/// The program looked for on `PATH` when [`PROGRAM_VAR`] is unset.
pub(super) const DEFAULT_PROGRAM: &str = "bwrap";

/// The package [`DEFAULT_PROGRAM`] comes in, as the person is told.
pub(super) const PACKAGE: &str = "the bubblewrap package";

/// The system folders a check reads, where they exist; a symlink (`/bin` to `usr/bin`) stays one.
const SYSTEM: [&str; 8] = [
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc",
];

/// Where the system keeps programs, last on a check's `PATH`.
const SYSTEM_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin";

/// A check's home: empty, in its own `/tmp`, gone when it ends.
const HOME: &str = "/tmp/home";

/// The programs a check gets besides those `.paja/commands` lists: the shell it runs in and git.
const ALWAYS: [&str; 2] = ["sh", "git"];

/// The `bwrap` to use, for [`PROGRAM_VAR`]'s value `var`: the program it names, none when it is
/// `off` or empty, else `bwrap` on `PATH`. None off Linux.
pub(super) fn program(var: Option<OsString>) -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    match var {
        Some(value) => {
            (!is_off(Some(value.clone()))).then(|| value.to_string_lossy().trim().into())
        }
        None => crate::platform::program_on_path(DEFAULT_PROGRAM)
            .map(|path| path.to_string_lossy().into_owned()),
    }
}

/// Whether [`PROGRAM_VAR`]'s value `var` says never to use `bwrap`: `off`, or empty.
pub(super) fn is_off(var: Option<OsString>) -> bool {
    var.is_some_and(|value| {
        let value = value.to_string_lossy();
        let value = value.trim();
        value.is_empty() || value.eq_ignore_ascii_case("off")
    })
}

/// What `paja run --check` suggests on Linux where there is no sandbox at all.
pub fn bwrap_hint() -> Option<String> {
    cfg!(target_os = "linux").then(|| {
        format!(
            "to confine Vasara's checks without Docker, install `{DEFAULT_PROGRAM}` ({PACKAGE})"
        )
    })
}

/// Vasara's checks under `bwrap`; everything else on the host.
#[derive(Debug)]
pub(super) struct Native {
    program: String,
    reach: Reach,
    /// The git directories every check may write, fixed when the run started.
    git_dirs: Vec<PathBuf>,
}

/// What a check may read besides the system, and the variables that say where it is.
#[derive(Debug, Clone, PartialEq)]
struct Reach {
    /// Dependency sources, the toolchain and the folders of the listed programs.
    readable: Vec<PathBuf>,
    /// The folders of the listed programs, first on a check's `PATH`, and of [`ALWAYS`]'s, last:
    /// the system's own `sh` and `git` come before another found elsewhere.
    path: [Vec<PathBuf>; 2],
    /// `CARGO_HOME` and `RUSTUP_HOME`. Cargo's home is an empty folder of its own inside, with
    /// its sources read-only in it, so its lock works and its configuration stays out.
    toolchain: [Option<PathBuf>; 2],
}

impl Reach {
    /// The reach for checks that may run `programs`, from this process's `PATH` and toolchain.
    fn find(programs: &[String]) -> Reach {
        let listed: Vec<&str> = programs.iter().map(String::as_str).collect();
        let keep_out = kept_out();
        let first = folders_of(&listed, &[], &keep_out);
        let last = folders_of(&ALWAYS, &first, &keep_out);
        let mut readable = crate::platform::dependency_roots();
        readable.extend(first.iter().chain(&last).cloned());
        Reach {
            readable,
            path: [first, last],
            toolchain: crate::platform::toolchain_homes(),
        }
    }

    /// Whether a check can read `program`, a path on the host.
    fn reads(&self, program: &Path) -> bool {
        let real = program
            .canonicalize()
            .unwrap_or_else(|_| program.to_path_buf());
        [program, &real]
            .iter()
            .all(|p| in_system(p) || self.readable.iter().any(|r| p.starts_with(r)))
    }
}

/// What no program's folder may expose, each as spelled and with links resolved: the person's
/// home (which a folder may not be or hold, but may be inside: `~/.cargo/bin`), and Paja's home
/// (which it may not be, hold or be inside).
#[derive(Debug, Default)]
struct KeepOut {
    home: Vec<PathBuf>,
    paja_home: Vec<PathBuf>,
}

fn kept_out() -> KeepOut {
    let spelled = |dir: Option<PathBuf>| -> Vec<PathBuf> {
        let dir = dir.into_iter();
        dir.flat_map(|d| [d.canonicalize().ok(), Some(d)])
            .flatten()
            .collect()
    };
    let paja_home = crate::home::Home::from_env()
        .ok()
        .map(|h| h.root().to_path_buf());
    KeepOut {
        home: spelled(crate::platform::home_dir()),
        paja_home: spelled(paja_home),
    }
}

/// Whether making `dir` readable would expose what `keep_out` names: it is relative, is or holds
/// the person's home (`~`, `/home`, `/`), or is, holds or is inside Paja's home.
fn exposes(dir: &Path, keep_out: &KeepOut) -> bool {
    !dir.is_absolute()
        || keep_out.home.iter().any(|h| h.starts_with(dir))
        || keep_out
            .paja_home
            .iter()
            .any(|p| p.starts_with(dir) || dir.starts_with(p))
}

/// The folders `names` are found in on `PATH` (as found, and with links resolved), outside the
/// system, not in `known`, and not exposing `keep_out`.
fn folders_of(names: &[&str], known: &[PathBuf], keep_out: &KeepOut) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for found in names
        .iter()
        .filter_map(|n| crate::platform::program_on_path(n))
    {
        let real = found.canonicalize().ok();
        for program in [Some(found), real].into_iter().flatten() {
            let dir = program.parent().map(Path::to_path_buf);
            let fits = |d: &PathBuf| !in_system(d) && !folders.contains(d) && !exposes(d, keep_out);
            if let Some(dir) = dir.filter(fits) {
                if !known.contains(&dir) {
                    folders.push(dir);
                }
            }
        }
    }
    folders
}

/// Whether `path` is under one of the [`SYSTEM`] folders.
fn in_system(path: &Path) -> bool {
    SYSTEM.iter().any(|s| path.starts_with(s))
}

/// The check commands in `checks` whose program a check under `bwrap` can't read: it is on
/// `PATH`, outside the system, the toolchain and the folders of `programs` (`.paja/commands`).
/// Shell words and programs given by path are not judged.
pub fn unreadable_checks(checks: &[String], programs: &[String]) -> Vec<String> {
    let reach = Reach::find(programs);
    checks
        .iter()
        .filter(|check| {
            let word = check.split_whitespace().find(|w| !w.contains('='));
            word.filter(|w| !w.contains('/'))
                .and_then(crate::platform::program_on_path)
                .is_some_and(|found| !reach.reads(&found))
        })
        .cloned()
        .collect()
}

/// `bwrap` for `choice`, its checks reaching the folders of `programs` and writing, besides
/// their worktree, `git_dir` (the repository's, as Mestari found it from the repository's path
/// when the run started, wherever it is: under the environments folder too). It is fixed here,
/// for the whole run: never read again from files a check can change (a worktree's `.git`, a
/// `commondir`). One that isn't a git directory, or is or holds the person's home or Paja's
/// home, stops the run.
pub(super) fn start(choice: &Choice, git_dir: &Path, programs: &[String]) -> Result<Native> {
    let program = choice
        .program
        .clone()
        .context("no bwrap program was chosen")?;
    Ok(Native {
        program,
        reach: Reach::find(programs),
        git_dirs: git_dirs(git_dir, &kept_out())?,
    })
}

/// `git_dir` (a `HEAD` file and an `objects` folder), as spelled and with links resolved; an
/// error when it isn't a git directory, or is or holds a folder of `keep_out`.
fn git_dirs(git_dir: &Path, keep_out: &KeepOut) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    if !(git_dir.join("HEAD").is_file() && git_dir.join("objects").is_dir()) {
        bail!(
            "{} is not a git directory (no HEAD and objects in it), so Vasara's checks can't be \
             given it to write under `bwrap`; run Paja in a checkout of a repository, or set \
             {PROGRAM_VAR}=off to run the checks on the host",
            git_dir.display()
        );
    }
    {
        for dir in [git_dir.canonicalize().ok(), Some(git_dir.to_path_buf())]
            .into_iter()
            .flatten()
        {
            let holds = |k: &PathBuf| k.starts_with(&dir);
            if !dir.is_absolute() || keep_out.home.iter().chain(&keep_out.paja_home).any(holds) {
                bail!(
                    "the repository's git directory {} is, or holds, your home folder or Paja's \
                     home, so Vasara's checks can't be given it to write under `bwrap`; move the \
                     repository into a folder of its own, or set {PROGRAM_VAR}=off to run the \
                     checks on the host",
                    dir.display()
                );
            }
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    Ok(dirs)
}

impl Sandbox for Native {
    fn backend(&self) -> Backend {
        Backend::Native
    }

    fn why(&self) -> Why {
        Why::Bwrap
    }

    fn kept_home(&self) -> Option<PathBuf> {
        None
    }

    fn command_for(&self, step: &Step<'_>, run: Run<'_>) -> Result<Command> {
        match run {
            Run::Script(script) => self.confined(step, script),
            Run::Program(_) | Run::Prompted(_) => Host { why: Why::Bwrap }.command_for(step, run),
        }
    }

    fn spelled_inside(&self, _path: &Path) -> Result<Option<String>> {
        Ok(None)
    }

    fn reaches_host_files(&self) -> bool {
        // The agents run on the host; only the checks are confined.
        true
    }

    fn has_transcript(&self, _id: &str) -> bool {
        true
    }

    fn sign_in_hint(&self) -> Option<String> {
        None
    }
}

impl Native {
    /// `script` under `bwrap` for `step`. `bwrap` is probed first: one that stopped working
    /// stops the run, never runs the check on the host.
    fn confined(&self, step: &Step<'_>, script: &str) -> Result<Command> {
        probe(&self.program).map_err(|cause| anyhow!("{}", lost(&self.program, &cause)))?;
        let mut cmd = crate::platform::command(&self.program);
        // `bwrap` hands its own environment to the check: only what is set here.
        cmd.env_clear();
        super::without_credentials(&mut cmd, step.home.path(), step.identity.to_vec());
        let [first, last] = &self.reach.path;
        let mut path: Vec<OsString> = first.iter().map(|p| p.into()).collect();
        path.push(SYSTEM_PATH.into());
        path.extend(last.iter().map(|p| p.into()));
        cmd.env("HOME", HOME).env("PATH", join(&path));
        for (var, dir) in ["CARGO_HOME", "RUSTUP_HOME"]
            .iter()
            .zip(&self.reach.toolchain)
        {
            if let Some(dir) = dir {
                cmd.env(var, dir);
            }
        }
        let mut writable = vec![step.dir.to_path_buf(), step.home.path().to_path_buf()];
        writable.extend(self.git_dirs.iter().cloned());
        let cargo_home = self.reach.toolchain[0].as_deref();
        cmd.args(profile(&self.reach.readable, &writable, cargo_home))
            .arg("--chdir")
            .arg(step.dir)
            .args(["--", "sh", "-c", script]);
        Ok(cmd)
    }
}

/// `parts` joined with `:`.
fn join(parts: &[OsString]) -> OsString {
    let mut joined = OsString::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            joined.push(":");
        }
        joined.push(part);
    }
    joined
}

/// One thing put in place inside, in the order `bwrap` is given them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Mount {
    Empty(PathBuf),
    Read(PathBuf),
    Write(PathBuf),
}

/// The options that put a check's world in place: no namespaces shared but the network; the
/// system read-only; `/tmp` and the home in it empty; then, parents before what is in them,
/// cargo's empty home, the `readable` folders and the `writable` ones.
fn profile(readable: &[PathBuf], writable: &[PathBuf], cargo_home: Option<&Path>) -> Vec<OsString> {
    let mut args: Vec<OsString> = base();
    args.extend(["--dir".into(), HOME.into()]);
    let mut mounts: Vec<Mount> = cargo_home
        .map(|c| Mount::Empty(c.into()))
        .into_iter()
        .collect();
    mounts.extend(readable.iter().cloned().map(Mount::Read));
    mounts.extend(writable.iter().cloned().map(Mount::Write));
    let depth = |m: &Mount| match m {
        Mount::Empty(p) | Mount::Read(p) | Mount::Write(p) => p.components().count(),
    };
    // Stable: at one depth an empty folder comes first and a writable one last.
    mounts.sort_by_key(|m| (depth(m), m.clone()));
    mounts.dedup();
    for mount in mounts {
        let (option, path): (&str, PathBuf) = match mount {
            Mount::Empty(p) => ("--tmpfs", p),
            Mount::Read(p) => ("--ro-bind-try", p),
            Mount::Write(p) => ("--bind", p),
        };
        args.push(option.into());
        if option != "--tmpfs" {
            args.push(path.clone().into());
        }
        args.push(path.into());
    }
    args
}

/// What every `bwrap` here starts with, the probe's included: the namespaces, `/proc`, `/dev`,
/// the system read-only and an empty `/tmp`.
fn base() -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--unshare-all",
        "--share-net",
        "--die-with-parent",
        "--new-session",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
    ]
    .map(OsString::from)
    .to_vec();
    for dir in SYSTEM.map(Path::new) {
        match std::fs::read_link(dir) {
            Ok(target) => args.extend(["--symlink".into(), target.into(), dir.into()]),
            Err(_) if dir.is_dir() => args.extend(["--ro-bind".into(), dir.into(), dir.into()]),
            Err(_) => {}
        }
    }
    args.extend(["--tmpfs".into(), "/tmp".into()]);
    args
}

/// Whether `program` (a `bwrap`) confines a process here: it runs `true` with the profile's
/// base within [`PROBE_LIMIT`]. The error says what failed and, where user namespaces are
/// restricted, says so.
pub fn probe(program: &str) -> std::result::Result<(), String> {
    let mut cmd = crate::platform::command(program);
    cmd.env_clear()
        .env("PATH", SYSTEM_PATH)
        .args(base())
        .args(["--", "true"]);
    let out =
        crate::platform::output_within(crate::platform::own_process_group(&mut cmd), PROBE_LIMIT);
    match out {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let restricted = ["namespace", "uid map", "Operation not permitted"]
                .iter()
                .any(|s| said.contains(s));
            let hint = if restricted {
                "; this system restricts unprivileged user namespaces, which `bwrap` needs (on \
                 Ubuntu, allow them for bwrap with an AppArmor profile, or set the sysctl \
                 kernel.apparmor_restrict_unprivileged_userns=0)"
            } else {
                ""
            };
            Err(format!("`{program}` failed: {said} ({}){hint}", out.status))
        }
        Err(err) => Err(format!(
            "`{program}` didn't run: {err} (the probe has {}s)",
            PROBE_LIMIT.as_secs()
        )),
    }
}

/// The error for a `bwrap` that confined this run's checks, or that a pool chose, and now
/// fails with `cause`.
pub(super) fn lost(program: &str, cause: &str) -> String {
    format!(
        "Vasara's checks run under `{program}` in this run, and it no longer works ({cause}), so \
         the run stops rather than run them on the host; fix it (`paja run --check` says how) \
         and run again, or set {PROGRAM_VAR}=off and start Paja again to run the checks on the \
         host"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option_paths(args: &[OsString], option: &str) -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == option)
            .map(|w| w[1].to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_profile_puts_parents_before_what_is_in_them() {
        let readable = [
            PathBuf::from("/h/.cargo/registry"),
            PathBuf::from("/h/.rustup"),
        ];
        let writable = [
            PathBuf::from("/tmp/w/env"),
            PathBuf::from("/tmp/w/repo/.git"),
        ];
        let args = profile(&readable, &writable, Some(Path::new("/h/.cargo")));
        let at = |option: &str, path: &str| {
            args.windows(2)
                .position(|w| w[0] == option && w[1] == path)
                .unwrap_or_else(|| panic!("no {option} {path} in {args:?}"))
        };
        // `/tmp` is emptied before the worktree goes in it, and cargo's home before its sources.
        assert!(at("--tmpfs", "/tmp") < at("--bind", "/tmp/w/env"));
        assert!(at("--tmpfs", "/h/.cargo") < at("--ro-bind-try", "/h/.cargo/registry"));
        assert!(at("--dir", HOME) > at("--tmpfs", "/tmp"));
        assert_eq!(
            option_paths(&args, "--bind"),
            ["/tmp/w/env", "/tmp/w/repo/.git"]
        );
        // Only the network is shared.
        assert!(args.iter().any(|a| a == "--unshare-all"));
        assert!(args.iter().any(|a| a == "--share-net"));
    }

    #[test]
    fn the_writable_git_directory_is_the_given_one_and_never_a_home() {
        let tmp = tempfile::tempdir().unwrap();
        // The repository's git directory inside Paja's environments folder, which is then
        // mounted as a whole and leaves it out of the sandbox's mounts: still writable.
        let envs = tmp.path().join("envs");
        let git = envs.join("scratch").join(".git");
        std::fs::create_dir_all(git.join("objects")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let inside = KeepOut {
            paja_home: vec![tmp.path().to_path_buf()],
            ..KeepOut::default()
        };
        let dirs = git_dirs(&git, &inside).unwrap();
        assert!(dirs.contains(&git), "{dirs:?}");
        // Not a git directory: said, not silently skipped.
        let err = git_dirs(&envs, &KeepOut::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not a git directory"), "{err}");
        // A git directory that is, or holds, a home is refused.
        for keep_out in [
            KeepOut {
                home: vec![git.join("me")],
                ..KeepOut::default()
            },
            KeepOut {
                paja_home: vec![git.clone()],
                ..KeepOut::default()
            },
        ] {
            let err = git_dirs(&git, &keep_out).unwrap_err().to_string();
            assert!(err.contains("PAJA_BWRAP=off"), "{err}");
        }
    }

    // Unix spellings: `/home/me` isn't an absolute path on Windows.
    #[cfg(unix)]
    #[test]
    fn a_programs_folder_may_not_expose_the_homes() {
        let keep_out = KeepOut {
            home: vec![PathBuf::from("/home/me")],
            paja_home: vec![PathBuf::from("/home/me/.paja")],
        };
        for exposing in [
            "/home/me",
            "/home",
            "/",
            "/home/me/.paja",
            "/home/me/.paja/bin",
            "bin",
            ".",
        ] {
            assert!(exposes(Path::new(exposing), &keep_out), "{exposing}");
        }
        for fine in ["/opt/tools", "/home/me/.cargo/bin", "/home/other/bin"] {
            assert!(!exposes(Path::new(fine), &keep_out), "{fine}");
        }
    }

    #[test]
    fn the_programs_off_bwrap_mean_no_bwrap() {
        for off in ["off", "OFF", " ", ""] {
            assert_eq!(program(Some(off.into())), None, "{off:?}");
        }
        let named = program(Some("/opt/bwrap".into()));
        assert_eq!(named.is_some(), cfg!(target_os = "linux"));
    }

    #[cfg(unix)]
    #[test]
    fn a_check_command_whose_program_is_out_of_reach_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let tool = tmp.path().join("odd-tool-for-paja-test");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let reach = Reach {
            readable: vec![PathBuf::from("/h/.cargo/bin")],
            path: [Vec::new(), Vec::new()],
            toolchain: [None, None],
        };
        assert!(!reach.reads(&tool));
        assert!(reach.reads(Path::new("/usr/bin/env")));
        assert!(reach.reads(Path::new("/h/.cargo/bin/cargo")));
    }
}
