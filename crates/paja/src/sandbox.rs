//! The sandbox: one long-lived Docker Sandboxes (`sbx`) sandbox that Mestari runs agent sessions
//! and Vasara's checks in, so the code they start can't reach the owner's files or credentials.
//! See "The sandbox" in `docs/design/architecture.md`.
//!
//! Mestari asks where code runs only through [`Sandbox`], which `sbx.rs` (the sandbox),
//! `native.rs` (the host, with Vasara's checks under `bwrap` on Linux) and `host.rs` (the host,
//! behind the deny-list hook) implement; [`current`] is the one in use.
//!
//! It is on by default whenever `sbx` is available ([`choose`], in `choice.rs`): `PAJA_SBX`
//! names the program, or, when it is unset, `sbx` on `PATH` that answers is used, else `bwrap`;
//! `PAJA_SBX=off` runs on the host. Once on, it fails closed. Nothing here needs Docker unless
//! `sbx` is there, so tests use a fake `sbx`.
//!
//! Everything Paja assumes about `sbx` is in this file: `sbx exec [-w DIR] [-e K=V] NAME -- CMD`,
//! `sbx create --name NAME AGENT PATH...`, that `sbx version` and `sbx ls` succeed when it and
//! the Docker engine it needs are working, and that a mounted path has the same absolute path
//! inside the sandbox.

mod choice;
mod git_shim;
mod host;
mod native;
mod probe;
mod sbx;
pub use choice::{
    choose, chosen, detected_earlier, host_allowed_fix, lost_sbx, may_start, named_program_fix,
    pass_to, pin, probe, probe_fix, take_passed, unattended_host_fix, Choice, UnattendedHost, Why,
    PASSED_VAR, PROBE_LIMIT, PROGRAM_VAR,
};
pub use host::without_credentials;
pub use native::{bwrap_hint, probe as probe_bwrap, unreadable_checks, PROGRAM_VAR as BWRAP_VAR};
pub use probe::probe_within;
pub use sbx::SetupFailed;

use anyhow::{bail, Result};
use git_shim::{redirect_from, GIT_SHIM, SHIM_LAST, WORKTREE_GITDIR_VAR, WORKTREE_ROOT_VAR};
use host::Host;
#[cfg(test)]
pub(crate) use sbx::REGISTRIES;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::{cell::RefCell, process::Command, sync::Arc};

/// The shared sandbox's name, and the start of each repository's own (`sbx/name.rs`).
const NAME: &str = "paja";

/// Names another sandbox than `paja`. Tests that run a real `sbx` set it, so they never touch
/// the sandbox the person works in.
pub const NAME_VAR: &str = "PAJA_SBX_NAME";

/// Where code in the sandbox keeps its throwaway `PAJA_HOME`: the sandbox's own `/tmp`, never a
/// path on the host.
pub const SCRATCH: &str = "/tmp/paja-home";

/// Puts `~/.local/bin`, where a `.paja/setup` links the programs it installs, and rustup's
/// directory on `PATH`, points `CARGO_TARGET_DIR` at the build directory
/// [`TARGET_VAR`] names, installs the git shim when the worktree needs one, then runs the
/// command it is given.
fn wrap() -> String {
    format!(
        r#"PATH="{SETUP_BIN}:$HOME/.cargo/bin:$PATH"; export PATH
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

/// Where the agents and checks a step starts run, in Mestari's terms: the one place that knows
/// whether that is a sandbox (`Sbx`, Docker Sandboxes), the host with the checks under `bwrap`
/// (`Native`), or the host (`Host`).
pub trait Sandbox: std::fmt::Debug + Send + Sync {
    /// Which kind it is, as the event log and the run's summary name it.
    fn backend(&self) -> Backend;

    /// Why agents and checks run here.
    fn why(&self) -> Why;

    /// The throwaway `PAJA_HOME` code inside keeps, when it keeps its own; `None` when one has
    /// to be made on the host for each step ([`scratch_home`] makes it).
    fn kept_home(&self) -> Option<PathBuf>;

    /// The command that runs `run` for `step`: in its worktree, with its throwaway home and git
    /// identity, and none of the owner's credentials.
    fn command_for(&self, step: &Step<'_>, run: Run<'_>) -> Result<Command>;

    /// `path`, a host path, as code inside spells it; `None` when that is the host's spelling.
    fn spelled_inside(&self, path: &Path) -> Result<Option<String>>;

    /// Whether the agents' code can reach the person's files and sign-ins, so the deny-list hook
    /// must guard their tool calls and a run nobody confirms needs the person's leave.
    fn reaches_host_files(&self) -> bool;

    /// Whether Claude Code's transcript of session `id` is still there to resume.
    fn has_transcript(&self, id: &str) -> bool;

    /// What to tell the person when Claude Code inside isn't signed in (output shows it:
    /// [`signed_out`]); `None` where its sign-in is the person's own.
    fn sign_in_hint(&self) -> Option<String>;
}

/// The kinds of place agents and checks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Sandbox,
    /// The host, with Vasara's checks under `bwrap`.
    Native,
    Host,
}

impl Backend {
    /// The word `run.started` records.
    pub fn as_str(self) -> &'static str {
        match self {
            Backend::Sandbox => "sandbox",
            Backend::Native => "native",
            Backend::Host => "host",
        }
    }

    /// The run's summary line about it.
    pub fn summary(self) -> &'static str {
        match self {
            Backend::Sandbox => "sandbox: in use",
            Backend::Native => {
                "sandbox: checks only (bwrap); agents run as this user under the deny-list hook"
            }
            Backend::Host => {
                "no sandbox: agents and the checks run as this user, with this user's files and \
                 sign-ins, and the deny-list hook is a guardrail, not a sandbox"
            }
        }
    }
}

/// The step a command runs for: its worktree, the throwaway home code there gets, and the
/// owner's git name and email, which commits need.
pub struct Step<'a> {
    pub dir: &'a Path,
    pub home: &'a ScratchHome,
    pub identity: &'a [(&'a str, String)],
}

/// What a step runs.
#[derive(Clone, Copy, Debug)]
pub enum Run<'a> {
    /// A program and its arguments.
    Program(&'a [String]),
    /// A program that reads all of Paja's stdin (an agent's prompt).
    Prompted(&'a [String]),
    /// A shell script (one of Vasara's checks).
    Script(&'a str),
}

/// A step's throwaway `PAJA_HOME`: made on the host for the step and removed when this is
/// dropped, or the one the sandbox keeps.
#[derive(Debug)]
pub struct ScratchHome {
    path: PathBuf,
    made: bool,
}

impl ScratchHome {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The directory made on the host for this step, if one was.
    pub fn on_host(&self) -> Option<&Path> {
        self.made.then_some(self.path.as_path())
    }
}

impl Drop for ScratchHome {
    fn drop(&mut self) {
        if self.made {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// The throwaway home a step in `near` gets from `sandbox`: the one it keeps, or a fresh one
/// made on the host.
pub fn scratch_home(sandbox: &dyn Sandbox, near: &Path) -> Result<ScratchHome> {
    Ok(match sandbox.kept_home() {
        Some(path) => ScratchHome { path, made: false },
        None => ScratchHome {
            path: host::scratch_dir(near)?,
            made: true,
        },
    })
}

thread_local! {
    // One slot per thread, not per process: a long-lived caller such as `paja mcp` runs each
    // call on a thread of its own, so two calls at once never start an agent in each other's
    // sandbox, or in none once the other has finished.
    static ACTIVE: RefCell<Option<Arc<dyn Sandbox>>> = const { RefCell::new(None) };
}

/// Use `sandbox` (or none) for the agents and checks this thread starts until the returned
/// guard is dropped, which puts back the sandbox in use before, on every way out. Guards are
/// dropped in the reverse order they were entered, as they are when each is bound to a local;
/// the guard can't be sent to another thread.
#[must_use = "the sandbox is in use only while the guard lives"]
pub fn enter(sandbox: impl Into<Option<Arc<dyn Sandbox>>>) -> Entered {
    Entered {
        before: ACTIVE.with(|slot| slot.replace(sandbox.into())),
        _thread: std::marker::PhantomData,
    }
}

/// The sandbox entered on this thread, if a step entered one.
fn active() -> Option<Arc<dyn Sandbox>> {
    ACTIVE.with(|slot| slot.borrow().clone())
}

/// Where the agents and checks this thread starts now run: the one entered, else the host, for
/// the reason the last step [`choose`] chose it, or the one [`chosen`] gives now.
pub fn current() -> Arc<dyn Sandbox> {
    active().unwrap_or_else(|| {
        let why = choice::last_host_why().unwrap_or_else(|| chosen().why);
        Arc::new(Host { why })
    })
}

/// What [`enter`] returns: while it lives, its sandbox is the thread's.
pub struct Entered {
    before: Option<Arc<dyn Sandbox>>,
    // Not `Send`: dropped on another thread, it would set that thread's slot instead.
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for Entered {
    fn drop(&mut self) {
        let before = self.before.take();
        ACTIVE.with(|slot| *slot.borrow_mut() = before);
    }
}

impl Choice {
    /// The host, when this choice is no sandbox; nothing has to be started for it.
    pub fn host(&self) -> Option<Arc<dyn Sandbox>> {
        match self.program {
            Some(_) => None,
            None => Some(Arc::new(Host { why: self.why })),
        }
    }
}

/// The sandbox's name: `PAJA_SBX_NAME`, or `paja`.
pub fn sandbox_name() -> String {
    std::env::var(NAME_VAR)
        .ok()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| NAME.to_string())
}

/// The project's setup script, read from the default branch.
pub const SETUP_FILE: &str = ".paja/setup";

/// Where a `.paja/setup` links the programs it installs: on `PATH` for every command in the
/// sandbox ([`wrap`]).
pub const SETUP_BIN: &str = "$HOME/.local/bin";

/// What a `.paja/setup` runs in, for whoever writes one: the sandbox's system, what it already
/// holds (Paja installs the C toolchain and `curl` first when they are missing) and its user.
pub const SETUP_SYSTEM: &str = "Ubuntu Linux (`uname -m` says `x86_64` or `aarch64`) with \
    `curl`, `git`, a C compiler and CA certificates, and the script runs as an ordinary user with \
    no root and no `sudo`";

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
/// For a choice of the host ([`Choice::host`]), nothing is started and `mounts` and `setup` are
/// not used. For `bwrap` ([`Why::Bwrap`]) neither is either: its checks use the host's tools,
/// read-only, from the system, the toolchain and the folders of `programs` (`.paja/commands`),
/// and write `git_dir`, the repository's git directory, wherever it is (also under a mount).
pub fn start(
    choice: &Choice,
    mounts: &[PathBuf],
    setup: Option<&str>,
    programs: &[String],
    git_dir: &Path,
) -> Result<Arc<dyn Sandbox>> {
    if let Some(host) = choice.host() {
        return Ok(host);
    }
    if !choice.runs_setup() {
        return Ok(Arc::new(native::start(choice, git_dir, programs)?));
    }
    Ok(Arc::new(sbx::start(choice, mounts, setup, git_dir)?))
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
fn draining_stdin(argv: &[String]) -> Vec<String> {
    let mut wrapped = vec!["sh".into(), "-c".into(), DRAIN.into(), "sh".into()];
    wrapped.extend(argv.iter().cloned());
    wrapped
}

/// Make an `sbx exec` command from `Sbx::command` pass Paja's stdin to the program in the
/// sandbox (`exec -i`), for a prompt written there. Any other command is left as it is.
fn keep_stdin(cmd: &mut Command) {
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

/// The variables `cmd` sets, as the pairs to pass into the sandbox. Removals are dropped: the
/// sandbox has none of the host's variables to remove.
fn env_of(cmd: &Command) -> Vec<(String, String)> {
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

    fn sbx() -> sbx::Sbx {
        sbx::Sbx {
            program: "sbx".into(),
            name: "paja".into(),
            why: Why::Set,
        }
    }

    fn made() -> Arc<dyn Sandbox> {
        Arc::new(sbx())
    }

    /// Whether `expected` is the sandbox entered on this thread (`None`: none is).
    fn is_active(expected: Option<&Arc<dyn Sandbox>>) -> bool {
        match (active(), expected) {
            (Some(now), Some(expected)) => Arc::ptr_eq(&now, expected),
            (None, None) => true,
            _ => false,
        }
    }

    #[test]
    fn a_sandbox_is_in_use_while_its_guard_lives_and_the_one_before_comes_back() {
        assert!(is_active(None));
        let outer_box = made();
        let outer = enter(Some(outer_box.clone()));
        assert!(is_active(Some(&outer_box)));
        {
            let _none = enter(None);
            assert!(is_active(None));
        }
        assert!(is_active(Some(&outer_box)));
        // An early return (here a `?`) drops the guard too, so the slot is never left set.
        let step = || -> Result<()> {
            let inner_box = made();
            let _inner = enter(Some(inner_box.clone()));
            assert!(is_active(Some(&inner_box)));
            assert!(!is_active(Some(&outer_box)));
            anyhow::bail!("the agent failed")
        };
        assert!(step().is_err());
        assert!(is_active(Some(&outer_box)));
        drop(outer);
        assert!(is_active(None));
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
            let mine = made();
            let _a = enter(Some(mine.clone()));
            a_out.wait(); // b enters its own
            b_out.wait(); // b has left its own
            is_active(Some(&mine))
        });
        let b = std::thread::spawn(move || {
            a_in.wait();
            let mine = made();
            let first = {
                let _b = enter(Some(mine.clone()));
                is_active(Some(&mine))
            };
            b_in.wait();
            (first, is_active(None))
        });
        assert!(a.join().unwrap());
        let (first, none_after) = b.join().unwrap();
        assert!(first);
        assert!(none_after);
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

    /// `root` as the shell spells it, so the test doesn't depend on the host's path style.
    pub(super) fn shell_path(root: &Path) -> String {
        if cfg!(windows) {
            windows_spelling(&root.to_string_lossy()).unwrap()
        } else {
            root.to_string_lossy().into_owned()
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
}
