//! The sandbox: one long-lived Docker Sandboxes (`sbx`) sandbox that Mestari runs agent sessions
//! and Vasara's checks in, so the code they start can't reach the owner's files or credentials.
//! See "The sandbox" in `docs/design/architecture.md`.
//!
//! It is on by default whenever `sbx` is available ([`choose`]): `PAJA_SBX` names the program,
//! or, when it is unset, `sbx` on `PATH` that answers is used; `PAJA_SBX=off` runs on the host.
//! Once on, it fails closed. Nothing here needs Docker unless `sbx` is there, so tests use a fake
//! `sbx`.
//!
//! Everything Paja assumes about `sbx` is in this file: `sbx exec [-w DIR] [-e K=V] NAME -- CMD`,
//! `sbx create --name NAME AGENT PATH...`, that `sbx version` and `sbx ls` succeed when it and
//! the Docker engine it needs are working, and that a mounted path has the same absolute path
//! inside the sandbox.

mod probe;
pub use probe::probe_within;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The environment variable that names the `sbx` program, or is `off` for the host.
pub const PROGRAM_VAR: &str = "PAJA_SBX";

/// Set on a child Paja (a pool's worker or planner) by [`pass_to`]: its parent's choice, as
/// `why:program` for a sandbox and `why` for the host, so the child runs where its parent
/// chose and says why. `PAJA_SBX` stays as the person set it. The child's `main` takes this out
/// of its environment as it starts ([`take_passed`]), so agents, checks and the Paja they run
/// never see it.
pub const PASSED_VAR: &str = "PAJA_SBX_PASSED";

/// The choice every [`chosen`] in this process returns, once set: by [`pin`], or by
/// [`take_passed`] from a parent's [`pass_to`].
static PINNED: std::sync::OnceLock<Choice> = std::sync::OnceLock::new();

/// Make every later [`chosen`] in this process return `choice` (the first pin wins). A pool
/// pins the choice it made, so its own daily triage runs where its workers do.
pub fn pin(choice: &Choice) {
    let _ = PINNED.set(choice.clone());
}

/// Read `PAJA_SBX_PASSED`, remove it from this process's environment, and [`pin`] the choice it
/// holds. Removing a variable is sound only while one thread runs: `paja`'s `main` calls this
/// first, before anything starts a thread, and nothing else may (Paja Desk and tests never
/// do, so they never honour it). A value that doesn't parse pins nothing, and the process
/// chooses for itself.
pub fn take_passed() {
    let Some(value) = std::env::var_os(PASSED_VAR) else {
        return;
    };
    std::env::remove_var(PASSED_VAR);
    if let Some(choice) = parse_passed(&value.to_string_lossy()) {
        pin(&choice);
    }
}

/// [`pass_to`]'s value read back.
fn parse_passed(value: &str) -> Option<Choice> {
    // The reason has no `:`, a Windows path does: split at the first.
    let (why, program) = match value.split_once(':') {
        Some((why, program)) => (why, Some(program.to_string())),
        None => (value, None),
    };
    let why = [Why::Set, Why::Detected, Why::Off, Why::NotFound]
        .into_iter()
        .find(|w| w.as_str() == why)?;
    // A program goes with a sandbox's reasons only.
    let sandbox = matches!(why, Why::Set | Why::Detected);
    (program.as_deref().is_some_and(|p| !p.is_empty()) == sandbox)
        .then_some(Choice { program, why })
}

/// The program looked for on `PATH` when [`PROGRAM_VAR`] is unset.
const DEFAULT_PROGRAM: &str = "sbx";

/// How long finding out whether a detected `sbx` works may take, so a stuck daemon can't hang a
/// run.
pub const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The sandbox's name. One per machine; it is reused by every run.
const NAME: &str = "paja";

/// Names another sandbox than `paja`. Tests that run a real `sbx` set it, so they never touch
/// the sandbox the person works in.
pub const NAME_VAR: &str = "PAJA_SBX_NAME";

/// Where code in the sandbox keeps its throwaway `PAJA_HOME`: the sandbox's own `/tmp`, never a
/// path on the host.
pub const SCRATCH: &str = "/tmp/paja-home";

/// The variables that tell the git shim where the worktree is, as the sandbox spells its paths.
const WORKTREE_ROOT_VAR: &str = "PAJA_WT_ROOT";
const WORKTREE_GITDIR_VAR: &str = "PAJA_WT_GITDIR";

/// A `git` that runs in the sandbox ahead of the real one when the worktree's `.git` file holds a
/// host path (`C:/.../.git/worktrees/x`) the sandbox can't resolve. A git command aimed at the
/// worktree (the current directory or the `-C` directories are inside it, after any other global
/// options) gets `--git-dir` and `--work-tree` in the sandbox's spelling; when the caller chose
/// its own work tree (`--work-tree` or a `GIT_WORK_TREE` naming another directory) it gets only
/// `--git-dir`, the repository git would find there itself. A caller that chose its own
/// repository (`--git-dir` or a `GIT_DIR` naming another directory) gets nothing added.
///
/// A git directory passed this way reaches the processes git starts as `GIT_DIR` and
/// `GIT_WORK_TREE`, so a nested git that does reach the shim could inherit the worktree's. Each is
/// decided on its own: an inherited `GIT_DIR` that is the worktree's git directory is cleared for
/// a command aimed outside the worktree, and an inherited `GIT_WORK_TREE` that is the worktree is
/// cleared for a command aimed outside it or at another repository of the caller's choosing,
/// and so is an inherited `GIT_INDEX_FILE` in the worktree's git directory. A value naming any
/// other directory is the caller's own and left alone. A caller that sets any of them to
/// the worktree's own can't be told from git handing it down, so it is treated the same way.
/// Git puts its own exec directory first on `PATH` for hooks and `!` aliases, so a git called
/// there usually runs the real git, not this shim. A relative value is read, as git reads it,
/// against the directory after any `-C`; git hands down absolute ones, except the `.` it gives
/// a hook as `GIT_WORK_TREE`, which a hook that runs git in another directory makes the
/// caller's own. Paths are compared by identity (`-ef`: each directory from the target up to
/// `/` against the root, and the git directories), not by spelling, so separators, case, short
/// names (`RUNNER~1`), symlinks and mount spellings don't matter. `clone` and `init` are never
/// redirected: they make a repository where their arguments say, so a test that clones from
/// inside the worktree gets a clone of its own, and an inherited worktree `GIT_DIR`,
/// `GIT_WORK_TREE` or `GIT_INDEX_FILE` is cleared for them. Only the subcommand as written
/// counts: an alias of them is redirected like any other command. A repository of its own
/// inside the worktree (one a test made there: a `.git` file, a `.git` directory holding a
/// `HEAD`, or a bare repository) is not the worktree, and commands in it are not redirected
/// either. An empty `.git` directory, which git passes over, doesn't count.
const GIT_SHIM: &str = r#"#!/bin/sh
# Every path below runs PAJA_REAL_GIT: never this shim itself, which would run forever.
if [ -z "$PAJA_REAL_GIT" ] || [ "$PAJA_REAL_GIT" -ef "$0" ]; then
  echo "paja git shim: PAJA_REAL_GIT (${PAJA_REAL_GIT:-unset}) is not a real git; it would run this shim again" >&2
  exit 127
fi
dir=.
want=0
skip=0
gd=none
wt=none
fgd=0
fwt=0
gdv=
ix=none
sub=
for a in "$@"; do
  if [ "$want" = 2 ]; then
    gdv=$a
    want=0
    continue
  fi
  if [ "$want" = 1 ]; then
    dir=$(cd "$dir" 2>/dev/null && cd "$a" 2>/dev/null && pwd -P) || dir=/nonexistent-paja
    want=0
    continue
  fi
  if [ "$skip" = 1 ]; then
    skip=0
    continue
  fi
  case "$a" in
    -C) want=1 ;;
    -c|--namespace|--super-prefix|--config-env|--attr-source) skip=1 ;;
    --git-dir) fgd=1; want=2 ;;
    --work-tree) fwt=1; skip=1 ;;
    --git-dir=*) fgd=1; gdv=${a#--git-dir=} ;;
    --work-tree=*) fwt=1 ;;
    -*) ;;
    *) sub=$a; break ;;
  esac
done
# Git reads a relative value after any `-C`.
at() { case "$1" in /*) printf '%s' "$1" ;; *) printf '%s' "$dir/$1" ;; esac; }
if [ -n "${GIT_DIR:-}" ]; then
  if [ "$GIT_DIR" = "$PAJA_WT_GITDIR" ] || [ "$(at "$GIT_DIR")" -ef "$PAJA_WT_GITDIR" ]; then gd=inherited; else gd=own; fi
fi
if [ -n "${GIT_WORK_TREE:-}" ]; then
  if [ "$GIT_WORK_TREE" = "$PAJA_WT_ROOT" ] || [ "$(at "$GIT_WORK_TREE")" -ef "$PAJA_WT_ROOT" ]; then wt=inherited; else wt=own; fi
fi
if [ -n "${GIT_INDEX_FILE:-}" ] && [ "$(dirname "$(at "$GIT_INDEX_FILE")")" -ef "$PAJA_WT_GITDIR" ]; then ix=inherited; fi
# `clone` and `init` make a repository where their arguments say, not the one the current
# directory is in: the worktree's git directory and work tree must not reach them (a clone
# would refuse, or check out into the worktree), unless the caller chose them.
case "$sub" in
  clone|init)
    if [ "$fgd" = 0 ] && [ "$gd" = inherited ]; then unset GIT_DIR; fi
    if [ "$fwt" = 0 ] && [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
    if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
    exec "$PAJA_REAL_GIT" "$@"
    ;;
esac
if [ "$fgd" = 1 ] || [ "$gd" = own ]; then
  # The caller chose a repository: the worktree's inherited work tree and index belong to it
  # only when that is the worktree's own git directory.
  chosen=${gdv:-$GIT_DIR}
  if [ "$fgd" = 0 ] || { [ "$chosen" != "$PAJA_WT_GITDIR" ] && ! [ "$(at "$chosen")" -ef "$PAJA_WT_GITDIR" ]; }; then
    if [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
    if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
  fi
  exec "$PAJA_REAL_GIT" "$@"
fi
p=$(cd "$dir" 2>/dev/null && pwd -P)
while [ -n "$p" ]; do
  if [ "$p" -ef "$PAJA_WT_ROOT" ]; then
    if [ "$fwt" = 1 ] || [ "$wt" = own ]; then
      exec "$PAJA_REAL_GIT" --git-dir="$PAJA_WT_GITDIR" "$@"
    fi
    exec "$PAJA_REAL_GIT" --git-dir="$PAJA_WT_GITDIR" --work-tree="$PAJA_WT_ROOT" "$@"
  fi
  # A repository of its own inside the worktree (a test's clone, or a bare one), found the way
  # git's own search finds one: a `.git` file, a `.git` directory with a HEAD, or a git
  # directory itself.
  if [ -f "$p/.git" ] || [ -f "$p/.git/HEAD" ] || { [ -f "$p/HEAD" ] && [ -d "$p/objects" ] && [ -d "$p/refs" ]; }; then
    break
  fi
  [ "$p" = / ] && break
  p=$(dirname "$p")
done
if [ "$gd" = inherited ]; then unset GIT_DIR; fi
if [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
exec "$PAJA_REAL_GIT" "$@""#;

/// The last line of [`GIT_SHIM`], the same in every release's shim, by which the wrapper knows a
/// `git` on `PATH` is a shim and not the real git.
const SHIM_LAST: &str = r#"exec "$PAJA_REAL_GIT" "$@""#;

/// Puts rustup's directory on `PATH`, points `CARGO_TARGET_DIR` at the build directory
/// [`TARGET_VAR`] names, installs the git shim when the worktree needs one, then runs the
/// command it is given.
fn wrap() -> String {
    format!(
        r#"PATH="$HOME/.cargo/bin:$PATH"; export PATH
if [ -n "${{{TARGET_VAR}:-}}" ]; then
  CARGO_TARGET_DIR="{TARGETS}/${{{TARGET_VAR}}}"; export CARGO_TARGET_DIR
  mkdir -p "$CARGO_TARGET_DIR" && pwd > "$CARGO_TARGET_DIR/{TARGET_DIR_FILE}" || true
fi
unset {TARGET_VAR}
# Run under a shim already (a check whose tests start the wrapper again), `git` on PATH is
# that shim, known by its last line, which every release's shim ends with: the real git is the
# one it runs, never the shim itself.
real_git=$(command -v git) || real_git=
if grep -qxF '{SHIM_LAST}' "$real_git" 2>/dev/null; then
  real_git=${{PAJA_REAL_GIT:-}}
  grep -qxF '{SHIM_LAST}' "$real_git" 2>/dev/null && real_git=
fi
# Only a path names a program the shim can run; a function or alias name would find the shim.
case "$real_git" in /*) ;; *) real_git= ;; esac
if [ -n "${{{WORKTREE_ROOT_VAR}:-}}" ] && [ -n "$real_git" ] && shim="$HOME/.paja-shim" && mkdir -p "$shim"; then
  cat > "$shim/git.$$" <<'PAJA_SHIM_END'
{GIT_SHIM}
PAJA_SHIM_END
  chmod +x "$shim/git.$$" && mv -f "$shim/git.$$" "$shim/git" && PAJA_REAL_GIT=$real_git && export PAJA_REAL_GIT && PATH="$shim:$PATH" && export PATH
fi
unset real_git
exec "$@""#
    )
}

/// Names the directory of [`TARGETS`] that cargo builds in for a command's working directory:
/// [`target_key`] of it. The wrapper turns it into `CARGO_TARGET_DIR` and removes it.
const TARGET_VAR: &str = "PAJA_TARGET";

/// Where cargo builds in the sandbox, one directory per working directory: on the sandbox's own
/// disk, never in the mounted worktree. On a Windows host the mount loses files the compiler has
/// just written (`rust-lld: cannot open ....rcgu.o`), and cargo's file locks there can't be
/// relied on to keep two cargo processes in one target directory apart.
const TARGETS: &str = "$HOME/.cache/paja-target";

/// The file in each of [`TARGETS`]' directories that names the working directory it builds for,
/// so [`PRUNE_TARGETS`] can remove the ones whose worktree is gone.
const TARGET_DIR_FILE: &str = ".paja-dir";

/// Removes the build directories whose worktree no longer exists. Only real directories (no
/// symlinks) that name their worktree are touched, and only when nothing in their top two levels
/// changed for an hour (the wrapper rewrites `.paja-dir` on every command, and cargo writes under
/// `debug/` while it builds), so a mount that is missing for a moment never costs a worker that is
/// building its build. A worktree made again at the same path in the instant between the checks
/// and the removal loses its new build, which costs one rebuild. A `find` that fails keeps the
/// build. It never fails.
const PRUNE_TARGETS: &str = r#"t="$HOME/.cache/paja-target"
if [ -d "$t" ] && [ ! -L "$t" ]; then
  for d in "$t"/*; do
    [ -d "$d" ] && [ ! -L "$d" ] && [ -f "$d/.paja-dir" ] && [ ! -L "$d/.paja-dir" ] || continue
    recent=$(find "$d" -maxdepth 2 -mmin -60 2>/dev/null) || continue
    [ -n "$recent" ] && continue
    w=$(cat "$d/.paja-dir")
    [ -n "$w" ] && [ ! -d "$w" ] && rm -rf "$d"
  done
fi
exit 0"#;

/// The directory name under [`TARGETS`] for the sandbox path `root`: its last component, made
/// safe for a file name, and a hash of the whole path, so two worktrees never share one.
fn target_key(root: &str) -> String {
    let name: String = root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        // A leading `.` would hide the directory from the prune's `*`.
        .trim_start_matches('.')
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || "-_.".contains(c) => c,
            _ => '_',
        })
        .take(64)
        .collect();
    format!("{name}-{}", &script_hash(root)[..12])
}

/// The worktree root and its git directory, both as the sandbox spells them, when `dot_git` (the
/// content of the worktree's `.git` file) points at a host path. `None` for a plain repository,
/// a relative gitdir (it resolves the same in the sandbox) or a host whose paths need no
/// translation.
fn redirect_from(root: &str, dot_git: &str) -> Result<Option<(String, String)>> {
    let Some(gitdir) = dot_git
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
    else {
        return Ok(None);
    };
    let translated = translate(gitdir)?;
    if translated == gitdir {
        return Ok(None);
    }
    Ok(Some((root.to_string(), translated)))
}

/// A shell function that runs a command (an `apt-get`), retrying while apt's lists or dpkg lock
/// is held. A fresh sandbox runs its own `apt-get` just after it starts. It tries
/// `$PAJA_APT_TRIES` times (default 60) `$PAJA_APT_INTERVAL` seconds apart (default 5), about
/// five minutes, then fails with apt's message, which names the lock. The output streams to
/// stdout as the command writes it. Tests override both variables.
const APT_RETRY: &str = r#"apt_retry() {
  tries=0
  max="${PAJA_APT_TRIES:-60}"
  log=$(mktemp) || return 1
  while :; do
    rm -f "$log.rc"
    # The output streams as it comes and is kept in the log; the status goes in a file, since
    # a pipe hides it.
    { "$@" 2>&1 || echo "$?" > "$log.rc"; } | tee "$log"
    if [ ! -e "$log.rc" ]; then
      rm -f "$log"
      return 0
    fi
    out=$(cat "$log")
    case "$out" in
      *"Could not get lock"*|*"Unable to lock"*)
        tries=$((tries + 1))
        if [ "$tries" -ge "$max" ]; then
          rm -f "$log" "$log.rc"
          printf '%s\n' "$out" >&2
          echo "apt's lock is still held after $tries tries (the lock is named above); wait for the other apt-get or dpkg to finish and run again" >&2
          return 1
        fi
        sleep "${PAJA_APT_INTERVAL:-5}"
        ;;
      *)
        rm -f "$log" "$log.rc"
        printf '%s\n' "$out" >&2
        return 1
        ;;
    esac
  done
}"#;

/// Installs a C toolchain when the sandbox lacks one. Runs as root (`sbx exec -u root`): the
/// agent user has no working `sudo` in the sandbox.
fn setup_root() -> String {
    format!(
        "set -e\n{APT_RETRY}\n\
         if ! command -v cc >/dev/null 2>&1 || ! command -v curl >/dev/null 2>&1; then\n  \
         apt_retry apt-get update\n  \
         apt_retry apt-get install -y build-essential curl ca-certificates git\nfi"
    )
}

/// Installs Rust (what Vasara's checks need) for the agent user, when the sandbox lacks it.
const SETUP_USER: &str = r#"set -e
if [ ! -x "$HOME/.cargo/bin/cargo" ] && ! command -v cargo >/dev/null 2>&1; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal -c rustfmt,clippy
fi"#;

/// Whether the toolchain is already there.
const TOOLCHAIN_CHECK: &str = "cc --version && cargo --version && rustfmt --version";

#[derive(Clone, Debug)]
pub struct Sbx {
    program: String,
    name: String,
    why: Why,
}

thread_local! {
    // One slot per thread, not per process: a long-lived caller such as `paja mcp` runs each
    // call on a thread of its own, so two calls at once never start an agent in each other's
    // sandbox, or in none once the other has finished.
    static ACTIVE: RefCell<Option<Sbx>> = const { RefCell::new(None) };
}

/// Use `sandbox` (or none) for the agents and checks this thread starts until the returned
/// guard is dropped, which puts back the sandbox in use before, on every way out. Guards are
/// dropped in the reverse order they were entered, as they are when each is bound to a local;
/// the guard can't be sent to another thread.
#[must_use = "the sandbox is in use only while the guard lives"]
pub fn enter(sandbox: Option<Sbx>) -> Entered {
    Entered {
        before: ACTIVE.with(|slot| slot.replace(sandbox)),
        _thread: std::marker::PhantomData,
    }
}

/// The sandbox in use on this thread, if the step started one.
pub fn active() -> Option<Sbx> {
    ACTIVE.with(|slot| slot.borrow().clone())
}

/// What [`enter`] returns: while it lives, its sandbox is the thread's.
pub struct Entered {
    before: Option<Sbx>,
    // Not `Send`: dropped on another thread, it would set that thread's slot instead.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for Entered {
    fn drop(&mut self) {
        let before = self.before.take();
        ACTIVE.with(|slot| *slot.borrow_mut() = before);
    }
}

/// Why agents and checks run where they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// [`PROGRAM_VAR`] names the program.
    Set,
    /// [`PROGRAM_VAR`] is unset, and `sbx` on `PATH` answered.
    Detected,
    /// [`PROGRAM_VAR`] is `off` (or empty): the host, without looking for `sbx`.
    Off,
    /// [`PROGRAM_VAR`] is unset, and there is no `sbx` on `PATH`: the host.
    NotFound,
}

impl Why {
    /// The word the event log and the JSON reports use.
    pub fn as_str(self) -> &'static str {
        match self {
            Why::Set => "set",
            Why::Detected => "detected",
            Why::Off => "off",
            Why::NotFound => "not_found",
        }
    }
}

/// Where agents and checks run: in the sandbox `program` names, or on the host (`None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub program: Option<String>,
    pub why: Why,
}

impl Choice {
    /// What the run's progress line and `paja run --check` say about it.
    pub fn describe(&self) -> String {
        let var = PROGRAM_VAR;
        match (&self.program, self.why) {
            (Some(program), Why::Detected) => format!(
                "the sandbox, with `{program}` found on PATH ({var}=off runs on the host instead)"
            ),
            (Some(program), _) => format!("the sandbox, with {var}={program}"),
            (None, Why::Off) => format!("no sandbox, as {var} is off"),
            (None, _) => format!("no sandbox, as there is no `{DEFAULT_PROGRAM}` on PATH"),
        }
    }
}

/// Which backend to use, read from [`PROGRAM_VAR`] and `PATH` without starting anything: the
/// program it names; the host when it is `off` or empty; when it is unset, `sbx` on `PATH`, or
/// the host when there is none. A detected `sbx` is [`probe`]d before it is used; a named one
/// fails, if it does, when it starts.
pub fn chosen() -> Choice {
    PINNED.get().cloned().unwrap_or_else(chosen_by_var)
}

/// Make `cmd`, a child Paja, use `choice`, made once by its parent, instead of choosing again:
/// a pool whose workers chose each for themselves could start one on the host after another
/// in the sandbox, were `sbx` to leave `PATH` while it runs. A detected `sbx` is probed again
/// in the child, which fails closed when it stopped working.
pub fn pass_to(choice: &Choice, cmd: &mut Command) {
    let value = match &choice.program {
        Some(program) => format!("{}:{program}", choice.why.as_str()),
        None => choice.why.as_str().to_string(),
    };
    cmd.env(PASSED_VAR, value);
}

fn chosen_by_var() -> Choice {
    match std::env::var_os(PROGRAM_VAR) {
        Some(value) => {
            let value = value.to_string_lossy().trim().to_string();
            if value.is_empty() || value.eq_ignore_ascii_case("off") {
                Choice {
                    program: None,
                    why: Why::Off,
                }
            } else {
                Choice {
                    program: Some(value),
                    why: Why::Set,
                }
            }
        }
        None => match crate::platform::program_on_path(DEFAULT_PROGRAM) {
            Some(path) => Choice {
                program: Some(path.to_string_lossy().into_owned()),
                why: Why::Detected,
            },
            None => Choice {
                program: None,
                why: Why::NotFound,
            },
        },
    }
}

/// Whether this process has used an `sbx` it found on `PATH`: once it has, a later step that
/// finds none stops rather than run on the host (`sbx` mid-upgrade, say).
static DETECTED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Why the last step [`choose`] chose for ran on the host, for [`backend_why`]: what was
/// chosen, never what `PATH` holds later.
static LAST_HOST_WHY: std::sync::Mutex<Option<Why>> = std::sync::Mutex::new(None);

/// Whether a run nobody confirms may run its agents and checks on the host: the person's
/// `unattended-host` setting (see `settings`), [`UnattendedHost::Refuse`] unless they chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnattendedHost {
    /// Such a run doesn't start ([`may_start`]).
    #[default]
    Refuse,
    /// Such a run starts, as this user, with nobody asked first.
    Allow,
}

/// Whether a run may start where `why` puts its agents and checks. One the person confirmed
/// (`confirmed`) starts anywhere: they read the summary's "no sandbox" line before answering.
/// One nobody confirms starts in a sandbox, or on the host only when `setting` allows it; the
/// error says why it is the host and both ways out.
pub fn may_start(confirmed: bool, why: Why, setting: UnattendedHost) -> Result<(), String> {
    match (confirmed, why, setting) {
        (true, _, _) | (_, Why::Set | Why::Detected, _) | (_, _, UnattendedHost::Allow) => Ok(()),
        (false, Why::Off | Why::NotFound, UnattendedHost::Refuse) => Err(format!(
            "this run asks nobody before it starts and has no sandbox, as {}, so its agents and \
             the code they write would run as this user, with this user's files and sign-ins; \
             {}",
            host_cause(why),
            unattended_host_fix(why)
        )),
    }
}

/// Why the host was chosen, as the refusal says it.
fn host_cause(why: Why) -> String {
    match why {
        Why::Off => format!("{PROGRAM_VAR} is off"),
        _ => format!("there is no `{DEFAULT_PROGRAM}` on PATH"),
    }
}

/// The two ways out of [`may_start`]'s refusal on the host, for `why`.
pub fn unattended_host_fix(why: Why) -> String {
    let sandboxed = match why {
        Why::Off => format!(
            "unset {PROGRAM_VAR} and install Docker Sandboxes (`{DEFAULT_PROGRAM}`) if it isn't, \
             so runs are sandboxed"
        ),
        _ => format!("install Docker Sandboxes (`{DEFAULT_PROGRAM}`) so runs are sandboxed"),
    };
    format!(
        "{sandboxed}, or allow unattended runs on the host with `paja settings set \
         unattended-host allow` (in Paja Desk: Settings)"
    )
}

/// [`chosen`], with a detected `sbx` [`probe`]d first: one that is installed but doesn't work
/// is an error that names the fix, never a silent fall back to the host. Neither is an `sbx`
/// that this process detected before and that has left `PATH` since.
pub fn choose() -> Result<Choice> {
    use std::sync::atomic::Ordering;
    let choice = chosen();
    match (&choice.program, choice.why) {
        (Some(program), Why::Detected) => {
            probe(program)?;
            DETECTED_ONCE.store(true, Ordering::Relaxed);
        }
        (None, Why::NotFound) if detected_earlier() => bail!("{}", lost_sbx()),
        _ => {}
    }
    if choice.program.is_none() {
        *LAST_HOST_WHY.lock().unwrap_or_else(|e| e.into_inner()) = Some(choice.why);
    }
    Ok(choice)
}

/// Whether this process has used an `sbx` it found on `PATH`, so finding none now is an error.
pub fn detected_earlier() -> bool {
    DETECTED_ONCE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The error for an `sbx` this process used and no longer finds on `PATH`.
pub fn lost_sbx() -> String {
    format!(
        "`{DEFAULT_PROGRAM}` was on PATH earlier in this run, so its agents ran in the sandbox, \
         and now it isn't; put Docker Sandboxes (`{DEFAULT_PROGRAM}`) back on PATH, or set \
         {PROGRAM_VAR}=off and start Paja again (`paja mcp` too) to use the host"
    )
}

/// The sandbox's name: `PAJA_SBX_NAME`, or `paja`.
pub fn sandbox_name() -> String {
    std::env::var(NAME_VAR)
        .ok()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| NAME.to_string())
}

/// Whether `program` (an `sbx`) works: `version` succeeds, and so does `ls`, which needs the
/// Docker engine. Both together are stopped after [`PROBE_LIMIT`]. The error names the fix.
pub fn probe(program: &str) -> Result<()> {
    let Err(cause) = probe_within(program, PROBE_LIMIT) else {
        return Ok(());
    };
    bail!(
        "`{program}` was found on PATH, so Paja runs agents and checks in its sandbox, but {cause}. \
         {}",
        probe_fix(program)
    )
}

/// What to do about an `sbx` that fails [`probe`].
pub fn probe_fix(program: &str) -> String {
    let name = sandbox_name();
    format!(
        "Start Docker Desktop (the engine `sbx` needs) and run again; if the sandbox `{name}` \
         exists and isn't signed in, run `{program} exec -it {name} claude` and type `/login`; or \
         set {PROGRAM_VAR}=off to run on the host, behind the deny-list hook only"
    )
}

/// The project's setup script, read from the default branch.
pub const SETUP_FILE: &str = ".paja/setup";

/// Where the sandbox keeps the hash of the `.paja/setup` script that last succeeded in it, so
/// the script runs again only when it changes. It lives in the sandbox's home: it describes the
/// sandbox, so it goes away with it.
const SETUP_MARKER: &str = "$HOME/.paja-setup-hash";

/// How many of a failed setup script's last output lines go into the error.
const SETUP_TAIL_LINES: usize = 20;

/// A stable hash (FNV-1a, 64 bits) of `text`, as hex. It only has to notice a changed script.
fn script_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Start (or reuse) the sandbox of `program` with `mounts` reachable inside it: an error, never
/// a silent fallback, when it can't start. `setup` is the project's `.paja/setup` from the
/// default branch; without it the sandbox gets the Rust toolchain.
pub fn start(choice: &Choice, mounts: &[PathBuf], setup: Option<&str>) -> Result<Sbx> {
    let program = choice
        .program
        .as_deref()
        .context("no sandbox program was chosen")?;
    let sbx = Sbx {
        program: program.to_string(),
        why: choice.why,
        name: sandbox_name(),
    };
    if sbx.exec_ok("true").is_err() {
        let mut create = crate::platform::command(&sbx.program);
        create
            .args(["create", "--name", &sbx.name, "claude"])
            .args(mounts);
        let out = create
            .stdin(Stdio::null())
            .output()
            .with_context(|| sbx.unavailable())?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.contains("already exists") {
                bail!(
                    "the sandbox `{name}` already exists but its mounts don't match this run (a \
                     removed factory home or directory?): {}; remove it with `{} rm {name}` and \
                     run again",
                    stderr.trim(),
                    sbx.program,
                    name = sbx.name
                );
            }
            bail!(
                "creating the sandbox with `{} create --name {} claude ...` failed: {}; {}",
                sbx.program,
                sbx.name,
                String::from_utf8_lossy(&out.stderr).trim(),
                sbx.fix()
            );
        }
        sbx.exec_ok("true").with_context(|| {
            format!(
                "the sandbox `{}` was created but won't run commands; {}",
                sbx.name,
                sbx.fix()
            )
        })?;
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
    let _ = sbx.exec_ok(PRUNE_TARGETS);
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

/// `path` as the sandbox spells it. The sandbox is Linux: on Windows `C:\a\b` is `/c/a/b` there
/// (drive letter lower-cased, backslashes to slashes); elsewhere the path is unchanged. A UNC
/// path has no such spelling and is refused. Use this for every host path handed to `sbx` for
/// use inside the sandbox (`exec -w`, command lines, variables), but not for `sbx create`
/// mounts, which `sbx` reads on the host.
pub fn in_sandbox_path(path: &Path) -> Result<String> {
    translate(&path.to_string_lossy())
}

fn translate(path: &str) -> Result<String> {
    if cfg!(windows) {
        windows_spelling(path)
    } else {
        Ok(path.to_string())
    }
}

/// The sandbox spelling of a Windows host path. Separate from `translate` so its rules are
/// tested on every platform, not only on Windows.
fn windows_spelling(path: &str) -> Result<String> {
    // `\\?\C:\a` is the verbatim form of a drive path; `\\?\UNC\..` and `\\server\..` are UNC.
    let plain = path.strip_prefix(r"\\?\").unwrap_or(path);
    let b = plain.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let rest = &plain[2..];
        if rest.is_empty() || rest.starts_with(['\\', '/']) {
            let rest = rest.replace('\\', "/");
            return Ok(format!("/{}{}", (b[0] as char).to_ascii_lowercase(), rest));
        }
        bail!("`{path}` is a drive-relative path; give the full path, like `C:\\dir`");
    }
    if plain.starts_with(r"\\") || plain.starts_with("//") || path.starts_with(r"\\?\") {
        bail!(
            "`{path}` is a network (UNC) path, which the sandbox can't mount; use a directory on \
             a local drive, such as `C:\\...`, for the factory home and the repository"
        );
    }
    // Already a Linux-style path (`/work`, `/`).
    Ok(path.replace('\\', "/"))
}

/// The script that succeeds when Claude Code's transcript of session `id` is in the home.
fn transcript_script(id: &str) -> String {
    format!("ls \"$HOME\"/.claude/projects/*/{id}.jsonl >/dev/null 2>&1")
}

/// The shell script [`draining_stdin`] runs in the sandbox: read all of stdin (the `.` keeps
/// trailing newlines through `$(...)`), then become the program with it on a here-document.
/// The end marker is matched before `$p` is expanded, so no line of the prompt can end it.
const DRAIN: &str =
    "p=$(cat; echo .) && p=${p%.} && exec \"$@\" <<PAJA_PROMPT_END\n$p\nPAJA_PROMPT_END";

/// `argv` wrapped so that, in the sandbox, all of its stdin is read before the program starts,
/// and the program, which replaces the shell, gets it back on its own stdin. `sbx exec -i` never
/// returns when the program in the sandbox exits before it has read all of its stdin (the
/// sandbox's copy of stdin fails with a broken pipe), as an agent that fails early does; read
/// to the end first, the copy always completes. Nothing is written outside the sandbox, so
/// nothing there can redirect it. The program sees the text with one newline added; it is for
/// text, since the shell drops NUL bytes.
pub fn draining_stdin(argv: &[String]) -> Vec<String> {
    let mut wrapped = vec!["sh".into(), "-c".into(), DRAIN.into(), "sh".into()];
    wrapped.extend(argv.iter().cloned());
    wrapped
}

/// Make an `sbx exec` command from [`Sbx::command`] pass Paja's stdin to the program in the
/// sandbox (`exec -i`), for a prompt written there. Any other command is left as it is.
pub fn keep_stdin(cmd: &mut Command) {
    let args: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_os_string()).collect();
    if args.first().map(|a| a == "exec") != Some(true) {
        return;
    }
    let mut kept = crate::platform::command(cmd.get_program());
    kept.arg("exec").arg("-i").args(&args[1..]);
    for (key, value) in cmd.get_envs() {
        match value {
            Some(value) => kept.env(key, value),
            None => kept.env_remove(key),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        kept.current_dir(dir);
    }
    *cmd = kept;
}

/// Why the agents and checks a step starts now run where they do: the sandbox in use and why it
/// was chosen, or why there is none.
pub fn backend_why() -> Why {
    active().map_or_else(
        || {
            LAST_HOST_WHY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or_else(|| chosen().why)
        },
        |sbx| sbx.why,
    )
}

impl Sbx {
    /// Why this sandbox was chosen.
    pub fn why(&self) -> Why {
        self.why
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
    /// [`TARGET_VAR`], which the wrapper turns into `CARGO_TARGET_DIR`. The
    /// sandbox does not inherit the host's environment, so nothing else reaches it.
    pub fn command(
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
        cmd.arg("-e")
            .arg(format!("{TARGET_VAR}={}", target_key(&root)));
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

    /// The command that runs the shell script `script` (a check) in the sandbox.
    pub fn script(&self, dir: &Path, env: &[(String, String)], script: &str) -> Result<Command> {
        self.command(
            dir,
            env,
            &["sh".to_string(), "-c".to_string(), script.to_string()],
        )
    }

    /// Whether Claude Code's transcript of session `id` is in the sandbox's home, which a resume
    /// needs. Only a plain id (letters, digits, `-`) is looked for; anything else says no.
    pub fn has_transcript(&self, id: &str) -> bool {
        id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && self.exec_ok(&transcript_script(id)).is_ok()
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
            bail!(
                "`.paja/setup` failed in the sandbox `{}` ({}); its last output:\n{}\n{fix}",
                self.name,
                out.status,
                tail
            );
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

    /// What to tell the person when Claude Code inside the sandbox isn't signed in.
    pub fn sign_in_hint(&self) -> String {
        format!(
            "Claude Code inside the sandbox is not signed in. Sign in once: run `{} exec -it {} \
             claude`, type `/login` and follow the prompts, then answer this with \
             `paja work answer <number> \"signed in\"`",
            self.program, self.name
        )
    }
}

/// The variables `cmd` sets, as the pairs to pass into the sandbox. Removals are dropped: the
/// sandbox has none of the host's variables to remove.
pub fn env_of(cmd: &Command) -> Vec<(String, String)> {
    cmd.get_envs()
        .filter_map(|(k, v)| {
            Some((
                k.to_string_lossy().into_owned(),
                v?.to_string_lossy().into_owned(),
            ))
        })
        .collect()
}

/// Whether what Claude Code printed says it isn't signed in.
pub fn signed_out(stdout: &str, stderr: &str) -> bool {
    let said = |text: &str| {
        let text = text.to_lowercase();
        text.contains("not logged in") || text.contains("please run /login")
    };
    match serde_json::from_str::<Value>(stdout) {
        Ok(value) => value["is_error"] == true && said(value["result"].as_str().unwrap_or("")),
        Err(_) => said(stdout) || said(stderr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sbx() -> Sbx {
        Sbx {
            program: "sbx".into(),
            name: "paja".into(),
            why: Why::Set,
        }
    }

    fn named(name: &str) -> Option<Sbx> {
        Some(Sbx {
            program: "sbx".into(),
            name: name.into(),
            why: Why::Set,
        })
    }

    fn active_name() -> Option<String> {
        active().map(|s| s.name)
    }

    #[test]
    fn a_run_nobody_confirms_starts_on_the_host_only_when_the_person_allowed_it() {
        use UnattendedHost::{Allow, Refuse};
        for why in [Why::Set, Why::Detected, Why::Off, Why::NotFound] {
            for setting in [Refuse, Allow] {
                // Confirmed, the person decided for this run.
                assert_eq!(may_start(true, why, setting), Ok(()), "{why:?} {setting:?}");
                let unconfirmed = may_start(false, why, setting);
                let host = matches!(why, Why::Off | Why::NotFound);
                if host && setting == Refuse {
                    let err = unconfirmed.unwrap_err();
                    assert!(err.contains("Docker Sandboxes (`sbx`)"), "{err}");
                    assert!(
                        err.contains("paja settings set unattended-host allow"),
                        "{err}"
                    );
                    assert_eq!(err.contains("unset PAJA_SBX"), why == Why::Off, "{err}");
                } else {
                    assert_eq!(unconfirmed, Ok(()), "{why:?} {setting:?}");
                }
            }
        }
        assert_eq!(UnattendedHost::default(), Refuse);
    }

    #[test]
    fn a_sandbox_is_in_use_while_its_guard_lives_and_the_one_before_comes_back() {
        assert!(active().is_none());
        let outer = enter(named("outer"));
        assert_eq!(active_name().as_deref(), Some("outer"));
        {
            let _none = enter(None);
            assert!(active().is_none());
        }
        assert_eq!(active_name().as_deref(), Some("outer"));
        // An early return (here a `?`) drops the guard too, so the slot is never left set.
        let step = || -> Result<()> {
            let _inner = enter(named("inner"));
            assert_eq!(active_name().as_deref(), Some("inner"));
            anyhow::bail!("the agent failed")
        };
        assert!(step().is_err());
        assert_eq!(active_name().as_deref(), Some("outer"));
        drop(outer);
        assert!(active().is_none());
    }

    #[test]
    fn two_threads_at_once_each_keep_their_own_sandbox() {
        // As two `paja mcp` tool calls do: each enters its sandbox, and the other's entering
        // and leaving in between changes nothing for it.
        let (a_in, b_in) = (
            std::sync::Arc::new(std::sync::Barrier::new(2)),
            std::sync::Arc::new(std::sync::Barrier::new(2)),
        );
        let (a_out, b_out) = (a_in.clone(), b_in.clone());
        let a = std::thread::spawn(move || {
            let _a = enter(named("a"));
            a_out.wait(); // b enters its own
            b_out.wait(); // b has left its own
            active_name()
        });
        let b = std::thread::spawn(move || {
            a_in.wait();
            let first = {
                let _b = enter(named("b"));
                active_name()
            };
            b_in.wait();
            (first, active_name())
        });
        assert_eq!(a.join().unwrap().as_deref(), Some("a"));
        let (first, after) = b.join().unwrap();
        assert_eq!(first.as_deref(), Some("b"));
        assert_eq!(after, None);
    }

    #[cfg(unix)]
    #[test]
    fn draining_stdin_hands_the_program_all_of_stdin_and_becomes_it() {
        use std::io::Write;
        let input = "a \"b\" $x `y` \\n\n\n";
        let argv = draining_stdin(&["cat".to_string()]);
        assert_eq!(argv[..4], ["sh", "-c", DRAIN, "sh"]);
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("{input}\n"));
        // A program that exits without reading still leaves stdin read to the end, and its
        // own exit status is the wrapper's.
        let argv = draining_stdin(&["sh".into(), "-c".into(), "exit 7".into()]);
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&[b'x'; 300_000])
            .unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(7));
        // The shell hands its process over to the program, so stopping one stops the other.
        let argv = draining_stdin(&["sh".into(), "-c".into(), "echo $$".into()]);
        let shell = Command::new("sh")
            .args(["-c", "echo $$; exec \"$@\""])
            .arg("sh")
            .args(&argv)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let shell = String::from_utf8(shell.stdout).unwrap();
        let mut pids = shell.lines();
        assert_eq!(pids.next(), pids.next(), "{shell}");
    }

    #[test]
    fn keep_stdin_asks_sbx_exec_for_stdin() {
        let mut cmd = sbx()
            .command(Path::new("/work"), &[], &["claude".into(), "-p".into()])
            .unwrap();
        keep_stdin(&mut cmd);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(&args[..2], ["exec", "-i"]);
        assert_eq!(&args[args.len() - 2..], ["claude", "-p"]);
        // Anything else is untouched.
        let mut other = Command::new("sbx");
        other.args(["ls"]);
        keep_stdin(&mut other);
        assert_eq!(other.get_args().collect::<Vec<_>>(), ["ls"]);
    }

    #[test]
    fn commands_carry_only_the_variables_they_are_given() {
        let cmd = sbx()
            .command(
                Path::new("/work"),
                &[("A".into(), "1".into())],
                &["cargo".into(), "test".into()],
            )
            .unwrap();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(&args[..5], ["exec", "-w", "/work", "-e", "A=1"]);
        assert_eq!(args[5], "-e");
        assert_eq!(args[6], format!("{TARGET_VAR}={}", target_key("/work")));
        assert_eq!(&args[7..9], ["paja", "--"]);
        assert_eq!(&args[args.len() - 2..], ["cargo", "test"]);
    }

    #[test]
    fn pruning_looks_where_the_wrapper_builds() {
        assert!(
            PRUNE_TARGETS.contains(&format!("t=\"{TARGETS}\"")),
            "{PRUNE_TARGETS}"
        );
        assert!(
            PRUNE_TARGETS.contains(&format!("\"$d/{TARGET_DIR_FILE}\"")),
            "{PRUNE_TARGETS}"
        );
    }

    #[test]
    fn target_keys_differ_per_worktree_and_are_safe_file_names() {
        let a = target_key("/c/Users/x/.paja/envs/repo-1a2b3c-work-7");
        assert!(a.starts_with("repo-1a2b3c-work-7-"), "{a}");
        assert_ne!(a, target_key("/d/other/.paja/envs/repo-1a2b3c-work-7"));
        assert_eq!(a, target_key("/c/Users/x/.paja/envs/repo-1a2b3c-work-7"));
        let odd = target_key("/tmp/a b/$(x)\n/");
        assert!(
            odd.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
            "{odd}"
        );
        assert!(!target_key("/w/.hidden").starts_with('.'));
    }

    /// Cargo in the sandbox builds on the sandbox's own disk, one directory per worktree, and the
    /// directories of removed worktrees are pruned while others stay.
    #[test]
    fn cargo_builds_outside_the_mount_and_gone_worktrees_lose_their_build() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let home_s = shell_path(home.path());
        let run = |cwd: &Path, script: &str, target: Option<&str>| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", &wrap(), "sh", "sh", "-c", script])
                .current_dir(cwd)
                .env("HOME", &home_s)
                .env_remove("CARGO_TARGET_DIR")
                .env_remove(TARGET_VAR);
            if let Some(key) = target {
                cmd.env(TARGET_VAR, key);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let seen = run(
            work.path(),
            "echo \"$CARGO_TARGET_DIR|${PAJA_TARGET-unset}\"",
            Some("w-1"),
        );
        let dir = home.path().join(".cache").join("paja-target").join("w-1");
        // Git Bash on Windows spells HOME its own way (`/tmp/...` for the temp directory), so
        // only the part under HOME is compared; the marker below shows where it landed.
        assert!(
            seen.trim().ends_with("/.cache/paja-target/w-1|unset"),
            "{seen}"
        );
        assert!(dir.join(TARGET_DIR_FILE).is_file());
        // Without a key nothing is set: a command outside a worktree builds where it would.
        assert_eq!(
            run(work.path(), "echo \"${CARGO_TARGET_DIR-none}\"", None).trim(),
            "none"
        );

        let kept = tempfile::tempdir().unwrap();
        run(kept.path(), "true", Some("w-2"));
        let unnamed = home.path().join(".cache").join("paja-target").join("w-3");
        std::fs::create_dir_all(&unnamed).unwrap();
        let removed = work.path().to_path_buf();
        drop(work);
        assert!(!removed.exists());
        // Used a moment ago, the build stays: the worktree may only look gone for now.
        run(kept.path(), PRUNE_TARGETS, None);
        assert!(dir.is_dir(), "a build in use was removed");
        // Both builds unused since 2000: only whether its worktree is there decides.
        let targets = home.path().join(".cache").join("paja-target");
        run(
            &targets,
            "touch -t 200001010000 w-1/.paja-dir w-1 w-2/.paja-dir w-2",
            None,
        );
        run(kept.path(), PRUNE_TARGETS, None);
        assert!(!dir.exists(), "the gone worktree's build stayed");
        assert!(targets.join("w-2").join(TARGET_DIR_FILE).is_file());
        assert!(
            unnamed.is_dir(),
            "a directory that names no worktree was removed"
        );
    }

    /// Pruning never follows a symlink: not the build root, not a build directory, not a
    /// marker. (Unix only: Windows needs privileges to make symlinks.)
    #[cfg(unix)]
    #[test]
    fn pruning_never_follows_a_symlink() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let sh = |script: &str| {
            let out = Command::new("sh")
                .args(["-c", script])
                .current_dir(home.path())
                .env("HOME", home.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        // A stale build of a gone worktree, outside the build root.
        let elsewhere = home.path().join("elsewhere");
        let stale = elsewhere.join("b");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join(TARGET_DIR_FILE), "/gone/worktree\n").unwrap();
        sh("touch -t 200001010000 elsewhere/b/.paja-dir elsewhere/b");
        let root = home.path().join(".cache").join("paja-target");
        std::fs::create_dir_all(root.parent().unwrap()).unwrap();

        // The build root itself is a symlink.
        symlink(&elsewhere, &root).unwrap();
        sh(PRUNE_TARGETS);
        assert!(stale.is_dir(), "pruned through a symlinked build root");
        std::fs::remove_file(&root).unwrap();

        // A build directory that is a symlink, and one whose marker is.
        std::fs::create_dir_all(&root).unwrap();
        symlink(&stale, root.join("linked")).unwrap();
        let marked = root.join("marked");
        std::fs::create_dir_all(&marked).unwrap();
        symlink(stale.join(TARGET_DIR_FILE), marked.join(TARGET_DIR_FILE)).unwrap();
        sh("touch -h -t 200001010000 .cache/paja-target/linked .cache/paja-target/marked/.paja-dir .cache/paja-target/marked");
        sh(PRUNE_TARGETS);
        assert!(stale.is_dir(), "pruned through a symlinked build directory");
        assert!(
            root.join("linked").symlink_metadata().is_ok(),
            "removed a symlinked build directory"
        );
        assert!(marked.is_dir(), "pruned by a symlinked marker");
    }

    #[test]
    fn translate_uses_the_host_platform_rules() {
        if cfg!(windows) {
            assert_eq!(translate(r"C:\a").unwrap(), "/c/a");
            assert!(translate(r"\\server\share").is_err());
            return;
        }
        assert_eq!(translate("/home/a b/c").unwrap(), "/home/a b/c");
        assert_eq!(translate(r"//server/share").unwrap(), "//server/share");
    }

    #[test]
    fn windows_paths_get_the_sandbox_spelling() {
        assert_eq!(windows_spelling(r"C:\a\b").unwrap(), "/c/a/b");
        assert_eq!(windows_spelling(r"d:/a/b").unwrap(), "/d/a/b");
        assert_eq!(windows_spelling(r"C:\").unwrap(), "/c/");
        assert_eq!(windows_spelling("C:").unwrap(), "/c");
        assert_eq!(
            windows_spelling(r"C:\Users\A B\my repo").unwrap(),
            "/c/Users/A B/my repo"
        );
        assert_eq!(windows_spelling(r"\\?\C:\a").unwrap(), "/c/a");
        assert_eq!(windows_spelling("/").unwrap(), "/");
        assert_eq!(windows_spelling("/work").unwrap(), "/work");
    }

    #[test]
    fn windows_unc_paths_are_refused() {
        for unc in [
            r"\\server\share\a",
            r"\\?\UNC\server\share",
            "//server/share",
        ] {
            let err = windows_spelling(unc).unwrap_err().to_string();
            assert!(err.contains("UNC"), "{err}");
        }
        assert!(windows_spelling(r"C:dir").is_err());
    }

    #[test]
    fn a_host_gitdir_gets_the_sandbox_spelling() {
        let dot_git = "gitdir: C:/repo/.git/worktrees/w\n";
        if cfg!(windows) {
            assert_eq!(
                redirect_from("/c/envs/w", dot_git).unwrap(),
                Some((
                    "/c/envs/w".to_string(),
                    "/c/repo/.git/worktrees/w".to_string()
                ))
            );
        }
        // A relative gitdir resolves the same in the sandbox; a plain checkout has no file.
        assert_eq!(
            redirect_from("/w", "gitdir: ../repo/.git/worktrees/w\n").unwrap(),
            None
        );
        assert_eq!(redirect_from("/w", "not a gitdir file").unwrap(), None);
    }

    /// Run the git shim with a fake real git that prints the `GIT_DIR` and `GIT_WORK_TREE` it
    /// gets, from `cwd`, for worktree root `root_s` (as the sandbox would spell it).
    fn shim_sees(root_s: &str, cwd: &Path, args: &[&str]) -> String {
        shim_sees_with(root_s, cwd, args, None)
    }

    /// Like `shim_sees`, with `GIT_DIR` set in the shim's environment when given.
    fn shim_sees_with(root_s: &str, cwd: &Path, args: &[&str], git_dir: Option<&str>) -> String {
        let env: Vec<(&str, &str)> = git_dir.map(|g| ("GIT_DIR", g)).into_iter().collect();
        shim_sees_in(root_s, "/gitdirs/w", cwd, args, &env)
    }

    /// Like `shim_sees`, for the worktree git directory `gitdir_s` and with `env` set.
    fn shim_sees_in(
        root_s: &str,
        gitdir_s: &str,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> String {
        let tools = tempfile::tempdir().unwrap();
        let slash = |p: &Path| p.display().to_string().replace('\\', "/");
        let shim = tools.path().join("shim");
        let real = tools.path().join("real");
        std::fs::write(&shim, GIT_SHIM).unwrap();
        std::fs::write(
            &real,
            "#!/bin/sh\ndir=; tree=; wt=\nfor a in \"$@\"; do case \"$a\" in --git-dir=*) dir=${a#--git-dir=} ;; --work-tree=*) tree=${a#--work-tree=} ;; esac; done\nif [ -n \"${GIT_WORK_TREE:-}\" ]; then wt=\" wt=$GIT_WORK_TREE\"; fi\nif [ -n \"${GIT_INDEX_FILE:-}\" ]; then wt=\"$wt ix=$GIT_INDEX_FILE\"; fi\necho \"dir=$dir tree=$tree env=${GIT_DIR:-}$wt\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut cmd = Command::new("sh");
        cmd.arg(slash(&shim))
            .args(args)
            .current_dir(cwd)
            .env("PAJA_REAL_GIT", slash(&real))
            .env(WORKTREE_ROOT_VAR, root_s)
            .env(WORKTREE_GITDIR_VAR, gitdir_s)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .envs(env.iter().copied());
        let out = cmd.output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// `root` as the shell spells it, so the test doesn't depend on the host's path style.
    fn shell_path(root: &Path) -> String {
        if cfg!(windows) {
            windows_spelling(&root.to_string_lossy()).unwrap()
        } else {
            root.to_string_lossy().into_owned()
        }
    }

    #[test]
    fn the_git_shim_redirects_only_git_commands_aimed_at_the_worktree() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let other = tempfile::tempdir().unwrap();
        let root_s = shell_path(root.path());
        let hit = |out: String| out == format!("dir=/gitdirs/w tree={root_s} env=");
        let miss = |out: String| out == "dir= tree= env=";

        assert!(hit(shim_sees(&root_s, root.path(), &["status"])));
        assert!(hit(shim_sees(&root_s, &sub, &["status"])));
        assert!(miss(shim_sees(&root_s, other.path(), &["status"])));
        // `-C` moves the command into or out of the worktree.
        let sub_s = shell_path(&sub);
        let other_s = shell_path(other.path());
        assert!(hit(shim_sees(
            &root_s,
            other.path(),
            &["-C", &sub_s, "status"]
        )));
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["-C", &other_s, "status"]
        )));
        // Other global options before `-C` don't stop the scan.
        assert!(hit(shim_sees(
            &root_s,
            other.path(),
            &["-c", "k=v", "--no-pager", "-C", &sub_s, "status"]
        )));
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["--no-pager", "-c", "k=v", "-C", &other_s, "status"]
        )));
        // A `-C` after the subcommand belongs to the subcommand.
        assert!(miss(shim_sees(
            &root_s,
            other.path(),
            &["log", "-C", &sub_s]
        )));
        // A git directory the caller chose is left alone.
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["--git-dir", "/x", "status"]
        )));
    }

    #[test]
    fn the_git_shim_never_redirects_clone_init_or_a_repository_they_made() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let root_s = shell_path(root.path());
        let sub_s = shell_path(&sub);
        let miss = "dir= tree= env=";
        // From inside the worktree, as a test's `git clone` runs in the crate directory.
        for args in [
            &["clone", "-q", "/src", "/dst"][..],
            &["-c", "k=v", "clone", "/src", "/dst"],
            &["--attr-source", "HEAD", "clone", "/src", "/dst"],
            &["-C", &sub_s, "init", "-q", "/new"],
            &["init", "-q", "/new"],
        ] {
            assert_eq!(shim_sees(&root_s, &sub, args), miss, "{args:?}");
        }
        // The worktree's inherited git directory, work tree and index are cleared for them...
        // A real directory: the index is known by its directory's identity.
        let gitdir = tempfile::tempdir().unwrap();
        let gitdir_owned = shell_path(gitdir.path());
        let gitdir_s = gitdir_owned.as_str();
        let index = format!("{gitdir_s}/index");
        let inherited = [
            ("GIT_DIR", gitdir_s),
            ("GIT_WORK_TREE", root_s.as_str()),
            ("GIT_INDEX_FILE", index.as_str()),
        ];
        assert_eq!(
            shim_sees_in(
                &root_s,
                gitdir_s,
                root.path(),
                &["clone", "/s", "/d"],
                &inherited
            ),
            miss
        );
        // ...and a caller's own are kept.
        assert_eq!(
            shim_sees_in(
                &root_s,
                gitdir_s,
                root.path(),
                &["clone", "/s", "/d"],
                &[("GIT_DIR", "/x"), ("GIT_WORK_TREE", "/y")]
            ),
            "dir= tree= env=/x wt=/y"
        );
        // A repository made inside the worktree is its own: commands in it aren't redirected,
        // and the worktree's inherited git directory is cleared for them.
        let nested = sub.join("clone");
        std::fs::create_dir_all(nested.join(".git")).unwrap();
        // An empty `.git` is no repository: git passes over it, and so does the shim.
        assert_eq!(
            shim_sees(&root_s, &nested, &["log"]),
            format!("dir=/gitdirs/w tree={root_s} env=")
        );
        std::fs::write(nested.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let deeper = nested.join("src");
        std::fs::create_dir(&deeper).unwrap();
        assert_eq!(shim_sees(&root_s, &nested, &["log"]), miss);
        assert_eq!(shim_sees(&root_s, &deeper, &["status"]), miss);
        assert_eq!(
            shim_sees(&root_s, root.path(), &["-C", &shell_path(&nested), "log"]),
            miss
        );
        assert_eq!(
            shim_sees_in(&root_s, gitdir_s, &nested, &["log"], &inherited),
            miss
        );
        // A worktree made with `git worktree add` or `clone --separate-git-dir` has a `.git`
        // file, and a bare repository is a git directory itself.
        let linked = sub.join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(shim_sees(&root_s, &linked, &["log"]), miss);
        let bare = sub.join("b.git");
        std::fs::create_dir_all(bare.join("objects")).unwrap();
        std::fs::create_dir_all(bare.join("refs")).unwrap();
        std::fs::write(bare.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(shim_sees(&root_s, &bare, &["config", "x.y", "1"]), miss);
        // Only the subcommand counts: `clone` as an argument of another one is redirected.
        assert_eq!(
            shim_sees(&root_s, root.path(), &["log", "clone"]),
            format!("dir=/gitdirs/w tree={root_s} env=")
        );
    }

    #[test]
    fn the_git_shim_clears_an_inherited_git_dir_outside_the_worktree_only() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let root_s = shell_path(root.path());
        let other_s = shell_path(other.path());
        let inherited = Some("/gitdirs/w");
        let outside = "dir= tree= env=";
        // Git handed the worktree's git directory to a nested git aimed elsewhere: cleared.
        assert_eq!(
            shim_sees_with(&root_s, other.path(), &["status"], inherited),
            outside
        );
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["-C", &other_s, "status"], inherited),
            outside
        );
        // Inside the worktree it is still redirected.
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["status"], inherited),
            format!("dir=/gitdirs/w tree={root_s} env=/gitdirs/w")
        );
        // A caller's own GIT_DIR is left alone, inside the worktree or out.
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["status"], Some("/x")),
            "dir= tree= env=/x"
        );
        assert_eq!(
            shim_sees_with(&root_s, other.path(), &["status"], Some("/x")),
            "dir= tree= env=/x"
        );
    }

    #[test]
    fn the_git_shim_knows_the_inherited_git_directory_and_work_tree_by_identity() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let gitdirs = tempfile::tempdir().unwrap();
        let gitdir = gitdirs.path().join("w");
        std::fs::create_dir(&gitdir).unwrap();
        let root_s = shell_path(root.path());
        let gitdir_s = shell_path(&gitdir);
        // The same directories, spelled another way.
        let gitdir_other = format!("{}/./w", shell_path(gitdirs.path()));
        let root_other = format!("{root_s}/.");
        let sees = |cwd: &Path, env: &[(&str, &str)]| {
            shim_sees_in(&root_s, &gitdir_s, cwd, &["status"], env)
        };
        let outside = "dir= tree= env=";
        // Git handed the worktree's git directory down in another spelling: still cleared.
        assert_eq!(sees(other.path(), &[("GIT_DIR", &gitdir_other)]), outside);
        // An inherited GIT_WORK_TREE, with GIT_DIR or on its own, is cleared too.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_WORK_TREE", &root_s)]
            ),
            outside
        );
        assert_eq!(
            sees(other.path(), &[("GIT_WORK_TREE", &root_other)]),
            outside
        );
        // Inside the worktree it is redirected, the variable left as it was.
        assert_eq!(
            sees(root.path(), &[("GIT_WORK_TREE", &root_s)]),
            format!("dir={gitdir_s} tree={root_s} env= wt={root_s}")
        );
        // A work tree the caller chose is left alone; inside the worktree the command still gets
        // the worktree's git directory, which git would find there itself.
        let other_s = shell_path(other.path());
        assert_eq!(
            sees(root.path(), &[("GIT_WORK_TREE", &other_s)]),
            format!("dir={gitdir_s} tree= env= wt={other_s}")
        );
        assert_eq!(
            sees(other.path(), &[("GIT_WORK_TREE", &other_s)]),
            format!("dir= tree= env= wt={other_s}")
        );
        // Each variable is decided on its own: an inherited GIT_DIR beside the caller's own
        // GIT_WORK_TREE, or beside `--work-tree`, is still cleared outside the worktree.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_WORK_TREE", &other_s)]
            ),
            format!("dir= tree= env= wt={other_s}")
        );
        let flag = format!("--work-tree={other_s}");
        assert_eq!(
            shim_sees_in(
                &root_s,
                &gitdir_s,
                other.path(),
                &[&flag, "status"],
                &[("GIT_DIR", &gitdir_s)]
            ),
            format!("dir= tree={other_s} env=")
        );
        // Inside the worktree an inherited GIT_DIR in another spelling is still redirected.
        assert_eq!(
            sees(root.path(), &[("GIT_DIR", &gitdir_other)]),
            format!("dir={gitdir_s} tree={root_s} env={gitdir_other}")
        );
        // A repository the caller chose keeps its GIT_DIR, and loses the worktree's inherited
        // work tree, which isn't its.
        assert_eq!(
            sees(
                root.path(),
                &[("GIT_DIR", "/x"), ("GIT_WORK_TREE", &root_s)]
            ),
            "dir= tree= env=/x"
        );
        // So does `--git-dir` naming another repository, in either form; one naming the
        // worktree's own git directory keeps the work tree that goes with it.
        let flagged = |args: &[&str], env: &[(&str, &str)]| {
            shim_sees_in(&root_s, &gitdir_s, root.path(), args, env)
        };
        let inherited_tree = [("GIT_WORK_TREE", root_s.as_str())];
        assert_eq!(
            flagged(&["--git-dir=/x", "status"], &inherited_tree),
            "dir=/x tree= env="
        );
        assert_eq!(
            flagged(&["--git-dir", "/x", "status"], &inherited_tree),
            "dir= tree= env="
        );
        let own_dir = format!("--git-dir={gitdir_s}");
        assert_eq!(
            flagged(&[&own_dir, "status"], &inherited_tree),
            format!("dir={gitdir_s} tree= env= wt={root_s}")
        );
        let index = format!("{gitdir_s}/index");
        assert_eq!(
            flagged(
                &[&own_dir, "status"],
                &[("GIT_WORK_TREE", &root_s), ("GIT_INDEX_FILE", &index)]
            ),
            format!("dir={gitdir_s} tree= env= wt={root_s} ix={index}")
        );
        // A relative `GIT_WORK_TREE` is read after `-C` too: a hook's `.` is the worktree only
        // for a git run there.
        let other_s = other.path().to_str().unwrap();
        assert_eq!(
            flagged(&["-C", other_s, "status"], &[("GIT_WORK_TREE", ".")]),
            "dir= tree= env= wt=."
        );
        assert_eq!(
            flagged(&["status"], &[("GIT_WORK_TREE", ".")]),
            format!("dir={gitdir_s} tree={root_s} env= wt=.")
        );
        // A relative `--git-dir` is read after `-C`, as git reads it.
        let gitdirs_s = gitdirs.path().to_str().unwrap();
        assert_eq!(
            flagged(&["-C", gitdirs_s, "--git-dir=w", "status"], &inherited_tree),
            format!("dir=w tree= env= wt={root_s}")
        );
        assert_eq!(
            flagged(&["--git-dir", &gitdir_other, "status"], &inherited_tree),
            format!("dir= tree= env= wt={root_s}")
        );
        // An index file git handed down from the worktree's git directory goes with it.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_INDEX_FILE", &index)]
            ),
            outside
        );
        assert_eq!(
            sees(
                root.path(),
                &[("GIT_DIR", "/x"), ("GIT_INDEX_FILE", &index)]
            ),
            "dir= tree= env=/x"
        );
        // Inside the worktree it stays, beside the redirect.
        assert_eq!(
            sees(root.path(), &[("GIT_INDEX_FILE", &index)]),
            format!("dir={gitdir_s} tree={root_s} env= ix={index}")
        );
        // A symlink to the worktree's git directory is the same directory.
        #[cfg(unix)]
        {
            let link = gitdirs.path().join("link");
            std::os::unix::fs::symlink(&gitdir, &link).unwrap();
            let link_s = shell_path(&link);
            assert_eq!(sees(other.path(), &[("GIT_DIR", &link_s)]), outside);
        }
    }

    #[test]
    fn the_wrapper_installs_the_shim_only_for_a_worktree_that_needs_one() {
        let script = wrap();
        assert!(script.contains(WORKTREE_ROOT_VAR) && script.contains("PAJA_SHIM_END"));
        assert!(script.trim_end().ends_with(r#"exec "$@""#));
        let cmd = sbx()
            .command(Path::new("/work"), &[], &["true".into()])
            .unwrap();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args.iter().any(|a| a.starts_with(WORKTREE_ROOT_VAR)));
    }

    /// A check that runs inside the sandbox under the shim and whose tests start the wrapper
    /// again (Paja's own smoke tests do, through a fake `sbx`) inherits the shim on `PATH` and the
    /// worktree variables. The inner wrapper must still find the real git, not the shim, which
    /// would otherwise run itself forever. Every run here is ended after 20 seconds, so a
    /// regression fails instead of hanging the suite.
    #[cfg(unix)]
    #[test]
    fn a_wrapper_started_under_the_shim_still_runs_the_real_git() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let root_s = shell_path(&std::fs::canonicalize(root.path()).unwrap());
        let gitdir_s = format!("{root_s}/gitdir");
        let git = bin.path().join("git");
        std::fs::write(&git, "#!/bin/sh\necho \"real git $*\"\n").unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let wrapper = wrap();
        // Runs `cmd` to its end, or kills it and everything it started after 20 seconds:
        // (ended, success, stdout, stderr). It runs in a process group of its own, so a looping
        // grandchild that holds the output pipes is killed too and the wait returns.
        let bounded = |cmd: &mut Command| {
            use std::os::unix::process::CommandExt;
            let mut child = cmd
                .process_group(0)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let started = std::time::Instant::now();
            let ended = loop {
                if child.try_wait().unwrap().is_some() {
                    break true;
                }
                if started.elapsed() > std::time::Duration::from_secs(20) {
                    // SAFETY: killpg only sends a signal to the group this test started.
                    unsafe {
                        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
                    }
                    let _ = child.kill();
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            let out = child.wait_with_output().unwrap();
            (
                ended,
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        };
        let run = |cwd: &Path, argv: &[&str]| {
            bounded(
                Command::new("sh")
                    .args(["-c", &wrapper, "sh"])
                    .args(argv)
                    .current_dir(cwd)
                    .env("HOME", home.path())
                    .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
                    .env(WORKTREE_ROOT_VAR, &root_s)
                    .env(WORKTREE_GITDIR_VAR, &gitdir_s)
                    .env_remove("PAJA_REAL_GIT")
                    .env_remove(TARGET_VAR)
                    .env_remove("GIT_DIR")
                    .env_remove("GIT_WORK_TREE")
                    .env_remove("GIT_INDEX_FILE"),
            )
        };
        let inner =
            |args: &str| format!("sh -c '{}' sh git {args}", wrapper.replace('\'', r"'\''"));
        assert!(GIT_SHIM.trim_end().ends_with(SHIM_LAST));
        let in_worktree = format!("real git --git-dir={gitdir_s} --work-tree={root_s} status");
        // One wrapper: git is the shim, which runs the real git, in the worktree and outside.
        let (ended, ok, out, err) = run(root.path(), &["sh", "-c", "command -v git; git status"]);
        assert!(ended && ok, "{err}");
        assert!(out.contains(".paja-shim/git"), "{out}");
        assert!(out.contains(&in_worktree), "{out}");
        let (ended, ok, out, err) = run(elsewhere.path(), &["sh", "-c", "git status"]);
        assert!(ended && ok, "{err}");
        assert_eq!(out.trim(), "real git status");
        // A wrapper inside it (a test's fake sbx): still the real git, and it returns.
        let (ended, ok, out, err) = run(elsewhere.path(), &["sh", "-c", &inner("rev-parse -q")]);
        assert!(ended && ok, "{err}");
        assert_eq!(out.trim(), "real git rev-parse -q", "{err}");
        let (ended, ok, out, err) = run(root.path(), &["sh", "-c", &inner("status")]);
        assert!(ended && ok, "{err}");
        assert_eq!(out.trim(), in_worktree, "{err}");
        // A shim whose real git is itself stops with the reason instead of looping, on every
        // path: aimed at the worktree, outside it, and at a repository the caller chose.
        let shim = home.path().join(".paja-shim").join("git");
        for (cwd, args) in [
            (root.path(), &["status"][..]),
            (elsewhere.path(), &["status"][..]),
            (elsewhere.path(), &["--git-dir=/x", "status"][..]),
        ] {
            let (ended, _, _, err) = bounded(
                Command::new(&shim)
                    .args(args)
                    .current_dir(cwd)
                    .env(WORKTREE_ROOT_VAR, &root_s)
                    .env(WORKTREE_GITDIR_VAR, &gitdir_s)
                    .env("PAJA_REAL_GIT", &shim)
                    .env_remove("GIT_DIR")
                    .env_remove("GIT_WORK_TREE")
                    .env_remove("GIT_INDEX_FILE"),
            );
            assert!(ended, "the shim ran itself in {} {args:?}", cwd.display());
            assert!(err.contains("not a real git"), "{err}");
        }
        // A shim an earlier release wrote (no guard, no marker) ahead on PATH, as when the
        // installed Paja runs the checks of a newer one: the wrapper still keeps the real git.
        let old_bin = tempfile::tempdir().unwrap();
        let old_shim = old_bin.path().join("git");
        std::fs::write(&old_shim, format!("#!/bin/sh\n{SHIM_LAST}\n")).unwrap();
        std::fs::set_permissions(&old_shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (ended, ok, out, err) = bounded(
            Command::new("sh")
                .args(["-c", &wrapper, "sh", "git", "status"])
                .current_dir(elsewhere.path())
                .env("HOME", old_bin.path())
                .env(
                    "PATH",
                    format!(
                        "{}:{}:/usr/bin:/bin",
                        old_bin.path().display(),
                        bin.path().display()
                    ),
                )
                .env(WORKTREE_ROOT_VAR, &root_s)
                .env(WORKTREE_GITDIR_VAR, &gitdir_s)
                .env("PAJA_REAL_GIT", &git)
                .env_remove(TARGET_VAR)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE"),
        );
        assert!(ended && ok, "{err}");
        assert_eq!(out.trim(), "real git status", "{err}");
        // A git that is only a name (a shell function, say) is no real git: no shim goes in.
        let (ended, ok, out, err) = bounded(
            Command::new("sh")
                .args(["-c", &format!("command() {{ echo git; }}\n{wrapper}"), "sh"])
                .args(["sh", "-c", "echo \"[$PAJA_REAL_GIT]\""])
                .current_dir(elsewhere.path())
                .env("HOME", home.path())
                .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
                .env(WORKTREE_ROOT_VAR, &root_s)
                .env(WORKTREE_GITDIR_VAR, &gitdir_s)
                .env_remove("PAJA_REAL_GIT")
                .env_remove(TARGET_VAR),
        );
        assert!(ended && ok, "{err}");
        assert_eq!(out.trim(), "[]", "{err}");
    }

    #[test]
    fn a_signed_out_claude_is_told_apart_from_a_failed_one() {
        let out = r#"{"is_error": true, "result": "Not logged in · Please run /login"}"#;
        assert!(signed_out(out, ""));
        assert!(signed_out("", "Not logged in"));
        assert!(!signed_out(r#"{"is_error": true, "result": "boom"}"#, ""));
        assert!(!signed_out(r#"{"is_error": false, "result": "done"}"#, ""));
    }

    /// Run `apt_retry` over a fake `apt-get` (a shell function) that holds the lock for
    /// `held` calls, then succeeds. Returns whether it succeeded, its stdout and stderr.
    fn run_apt_retry(held: u32, tries: u32) -> (bool, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let counter = dir
            .path()
            .join("calls")
            .display()
            .to_string()
            .replace('\\', "/");
        let script = format!(
            "{APT_RETRY}\n\
             fake_apt() {{\n  n=$(cat '{counter}' 2>/dev/null || echo 0); n=$((n + 1)); \
             echo $n > '{counter}'\n  \
             if [ \"$n\" -le {held} ]; then\n    \
             echo 'E: Could not get lock /var/lib/apt/lists/lock. It is held by process 437 (apt-get)'\n    \
             return 100\n  fi\n  echo installed\n}}\n\
             apt_retry fake_apt update"
        );
        let out = Command::new("sh")
            .args(["-c", &script])
            .env("PAJA_APT_TRIES", tries.to_string())
            .env("PAJA_APT_INTERVAL", "0")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    #[test]
    fn apt_setup_waits_for_a_held_lock() {
        let (ok, stdout, stderr) = run_apt_retry(1, 5);
        assert!(ok, "{stderr}");
        assert!(stdout.contains("installed"), "{stdout}");
    }

    #[test]
    fn apt_setup_gives_up_naming_the_lock() {
        let (ok, _, stderr) = run_apt_retry(u32::MAX, 3);
        assert!(!ok);
        assert!(
            stderr.contains("/var/lib/apt/lists/lock") && stderr.contains("still held"),
            "{stderr}"
        );
    }

    #[test]
    fn the_transcript_script_finds_a_session_under_any_project() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude").join("projects").join("-work");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("abc-123.jsonl"), "{}\n").unwrap();
        let found = |id: &str| {
            Command::new("sh")
                .args(["-c", &transcript_script(id)])
                .env("HOME", home.path())
                .status()
                .unwrap()
                .success()
        };
        assert!(found("abc-123"));
        assert!(!found("other-id"));
    }

    #[test]
    fn setup_runs_apt_through_the_retry() {
        let script = setup_root();
        assert!(script.contains("apt_retry apt-get update"), "{script}");
        assert!(script.contains("apt_retry apt-get install"), "{script}");
    }

    #[cfg(unix)]
    #[test]
    fn a_working_sbx_passes_the_probe_and_a_broken_one_names_the_fix() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.to_string_lossy().into_owned()
        };
        assert!(probe(&script("ok", "exit 0")).is_ok());
        let engine = script(
            "engine",
            "[ \"$1\" = version ] && exit 0; echo 'engine down' >&2; exit 1",
        );
        let err = probe(&engine).unwrap_err().to_string();
        assert!(
            err.contains("ls` failed: engine down") && err.contains("Start Docker Desktop"),
            "{err}"
        );
        assert!(
            err.contains("/login") && err.contains("PAJA_SBX=off"),
            "{err}"
        );
        // A daemon that never answers is stopped at the limit, with its children.
        let stuck = script("stuck", "[ \"$1\" = version ] && exit 0; sleep 30");
        let started = std::time::Instant::now();
        let err = probe_within(&stuck, std::time::Duration::from_secs(1)).unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{err}"
        );
        assert!(
            err.contains("ls` failed") && err.contains("still running after"),
            "{err}"
        );
    }

    #[test]
    fn a_choice_passed_to_a_child_comes_back_whole() {
        let choices = [
            Choice {
                program: Some("/opt/bin/sbx".to_string()),
                why: Why::Detected,
            },
            Choice {
                program: Some(r"C:\Tools\sbx.exe".to_string()),
                why: Why::Set,
            },
            Choice {
                program: None,
                why: Why::NotFound,
            },
            Choice {
                program: None,
                why: Why::Off,
            },
        ];
        for choice in choices {
            let mut cmd = Command::new("paja");
            pass_to(&choice, &mut cmd);
            let vars: Vec<_> = cmd.get_envs().collect();
            // Only Paja's own variable: `PAJA_SBX` stays as the person set it.
            assert_eq!(vars.len(), 1, "{vars:?}");
            assert_eq!(vars[0].0, PASSED_VAR);
            let value = vars[0].1.unwrap().to_string_lossy().into_owned();
            assert_eq!(parse_passed(&value), Some(choice.clone()), "{value}");
        }
        for bad in [
            "",
            "maybe",
            "off:/opt/bin/sbx",
            "detected",
            "detected:",
            "not_found:sbx",
        ] {
            assert_eq!(parse_passed(bad), None, "{bad}");
        }
    }
}
