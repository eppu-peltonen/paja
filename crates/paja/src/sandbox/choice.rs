//! Where agents and checks run, and whether a run may start there: [`chosen`] reads `PAJA_SBX`,
//! `PAJA_BWRAP` and `PATH`; [`choose`] probes what it found; a pool hands its choice to the Paja
//! it starts ([`pass_to`]).

use std::process::Command;

use anyhow::{bail, Result};

use super::{native, probe_within};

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

/// Every reason, for reading one back.
const ALL_WHYS: [Why; 6] = [
    Why::Set,
    Why::Detected,
    Why::Bwrap,
    Why::Off,
    Why::NotFound,
    Why::BwrapFailed,
];

/// [`pass_to`]'s value read back.
fn parse_passed(value: &str) -> Option<Choice> {
    // The reason has no `:`, a Windows path does: split at the first.
    let (why, program) = match value.split_once(':') {
        Some((why, program)) => (why, Some(program.to_string())),
        None => (value, None),
    };
    let why = ALL_WHYS.into_iter().find(|w| w.as_str() == why)?;
    // A program goes with a sandbox's reasons only.
    (program.as_deref().is_some_and(|p| !p.is_empty()) == why.has_program()).then_some(Choice {
        program,
        why,
        cause: None,
    })
}

/// The program looked for on `PATH` when [`PROGRAM_VAR`] is unset.
pub(super) const DEFAULT_PROGRAM: &str = "sbx";

/// How long finding out whether a detected `sbx` (or `bwrap`) works may take, so a stuck daemon
/// can't hang a run.
pub const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Why agents and checks run where they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// [`PROGRAM_VAR`] names the program.
    Set,
    /// [`PROGRAM_VAR`] is unset, and `sbx` on `PATH` answered.
    Detected,
    /// [`PROGRAM_VAR`] is unset, there is no `sbx` on `PATH`, and `bwrap` (Linux) answered: it
    /// confines Vasara's checks, and the agents run on the host.
    Bwrap,
    /// [`PROGRAM_VAR`] is `off` (or empty): the host, without looking for `sbx`.
    Off,
    /// [`PROGRAM_VAR`] is unset, and there is no `sbx` (nor `bwrap`) on `PATH`: the host.
    NotFound,
    /// [`PROGRAM_VAR`] is unset, there is no `sbx` on `PATH`, and the `bwrap` there failed its
    /// probe before the run started: the host.
    BwrapFailed,
}

impl Why {
    /// The word the event log and the JSON reports use.
    pub fn as_str(self) -> &'static str {
        match self {
            Why::Set => "set",
            Why::Detected => "detected",
            Why::Bwrap => "bwrap",
            Why::Off => "off",
            Why::NotFound => "not_found",
            Why::BwrapFailed => "bwrap_failed",
        }
    }

    /// Whether a program goes with this reason.
    fn has_program(self) -> bool {
        matches!(self, Why::Set | Why::Detected | Why::Bwrap)
    }
}

/// Where agents and checks run: with the program `program` names (`sbx`, or `bwrap` for the
/// checks), or on the host (`None`). `cause` is what the probe said when it put the run on the
/// host.
/// A `.paja/setup` that ran in the sandbox and exited non-zero: the error's text holds the end of
/// its output. Other errors starting a sandbox (it won't create, a mount is missing) are not this.
#[derive(Debug)]
pub struct SetupFailed(pub String);

impl std::fmt::Display for SetupFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SetupFailed {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub program: Option<String>,
    pub why: Why,
    pub cause: Option<String>,
}

impl Choice {
    /// Whether the place this choice starts runs a project's `.paja/setup`: only the sandbox
    /// does; the host and `bwrap` use the computer's programs.
    pub fn runs_setup(&self) -> bool {
        self.program.is_some() && self.why != Why::Bwrap
    }

    /// What the run's progress line and `paja run --check` say about it.
    pub fn describe(&self) -> String {
        let var = PROGRAM_VAR;
        let bwrap_var = native::PROGRAM_VAR;
        match (&self.program, self.why) {
            (Some(program), Why::Detected) => format!(
                "the sandbox, with `{program}` found on PATH ({var}=off runs on the host instead)"
            ),
            (Some(program), Why::Bwrap) => format!(
                "Vasara's checks in a `bwrap` sandbox ({program}), as there is no \
                 `{DEFAULT_PROGRAM}` on PATH; agents run as this user under the deny-list hook \
                 ({bwrap_var}=off runs the checks on the host too)"
            ),
            (Some(program), _) => format!("the sandbox, with {var}={program}"),
            (None, Why::Off) => format!("no sandbox, as {var} is off"),
            (None, Why::BwrapFailed) => format!(
                "no sandbox, as there is no `{DEFAULT_PROGRAM}` on PATH and `bwrap` doesn't work \
                 here: {}",
                self.cause.as_deref().unwrap_or("its probe failed")
            ),
            (None, _) => format!("no sandbox, as there is no `{DEFAULT_PROGRAM}` on PATH"),
        }
    }
}

/// Which backend to use, read from [`PROGRAM_VAR`], `PAJA_BWRAP` and `PATH` without starting
/// anything: the program `PAJA_SBX` names; the host when it is `off` or empty; when it is unset,
/// `sbx` on `PATH`, else `bwrap` for the checks (Linux), else the host. A detected `sbx` or
/// `bwrap` is probed ([`choose`]) before it is used; a named one fails, if it does, when it
/// starts.
pub fn chosen() -> Choice {
    PINNED.get().cloned().unwrap_or_else(chosen_by_var)
}

/// Make `cmd`, a child Paja, use `choice`, made once by its parent, instead of choosing again:
/// a pool whose workers chose each for themselves could start one on the host after another
/// in the sandbox, were `sbx` to leave `PATH` while it runs. A detected `sbx` or `bwrap` is
/// probed again in the child, which fails closed when it stopped working.
pub fn pass_to(choice: &Choice, cmd: &mut Command) {
    let value = match &choice.program {
        Some(program) => format!("{}:{program}", choice.why.as_str()),
        None => choice.why.as_str().to_string(),
    };
    cmd.env(PASSED_VAR, value);
}

fn chosen_by_var() -> Choice {
    let [sbx, bwrap] = [PROGRAM_VAR, native::PROGRAM_VAR].map(crate::platform::env_os);
    let choice = |program: Option<String>, why| Choice {
        program,
        why,
        cause: None,
    };
    match sbx {
        Some(value) => {
            let value = value.to_string_lossy().trim().to_string();
            if value.is_empty() || value.eq_ignore_ascii_case("off") {
                choice(None, Why::Off)
            } else {
                choice(Some(value), Why::Set)
            }
        }
        None => match crate::platform::program_on_path(DEFAULT_PROGRAM) {
            Some(path) => choice(Some(path.to_string_lossy().into_owned()), Why::Detected),
            None => match native::program(bwrap) {
                Some(program) => choice(Some(program), Why::Bwrap),
                None => choice(None, Why::NotFound),
            },
        },
    }
}

/// Whether this process has used an `sbx` it found on `PATH`: once it has, a later step that
/// finds none stops rather than run on the host (`sbx` mid-upgrade, say).
static DETECTED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this process has run checks under `bwrap`: once it has, a later step whose `bwrap`
/// is gone or broken stops rather than run them on the host.
static BWRAP_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Why the last step [`choose`] chose for ran on the host, for [`super::current`]: what was
/// chosen, never what `PATH` holds later.
static LAST_HOST_WHY: std::sync::Mutex<Option<Why>> = std::sync::Mutex::new(None);

/// [`LAST_HOST_WHY`], when a step chose the host.
pub(super) fn last_host_why() -> Option<Why> {
    *LAST_HOST_WHY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether an unattended run, one nobody confirms, may run its agents and checks on the host: the
/// person's `unattended-host` setting (see `settings`), [`UnattendedHost::Refuse`] unless they
/// chose.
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
/// An unattended one starts in a sandbox, or with its agents on the host (`bwrap` confines
/// the checks only) only when `setting` allows it; the error says why and both ways out.
pub fn may_start(confirmed: bool, why: Why, setting: UnattendedHost) -> Result<(), String> {
    match (confirmed, why, setting) {
        (true, _, _) | (_, Why::Set | Why::Detected, _) | (_, _, UnattendedHost::Allow) => Ok(()),
        (false, _, UnattendedHost::Refuse) => Err(format!(
            "this run is unattended (it doesn't ask you before it starts) and has no sandbox, \
             as {}, so its agents and the code they write would run directly on this \
             computer, as you, with your files and sign-ins; {}",
            host_cause(why),
            unattended_host_fix(why)
        )),
    }
}

/// Why the host was chosen, as the refusal says it.
fn host_cause(why: Why) -> String {
    match why {
        Why::Off => format!("{PROGRAM_VAR} is off"),
        Why::Bwrap => {
            format!("there is no `{DEFAULT_PROGRAM}` on PATH and `bwrap` confines the checks only")
        }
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
        "{sandboxed}, or let unattended runs start without a sandbox with `paja settings set \
         unattended-host allow` (in Paja Desk: Settings, \"Unattended runs without a \
         sandbox\")"
    )
}

/// What `paja run --check` says to do about the program [`PROGRAM_VAR`] names, when it
/// `started` but `version` failed, or didn't run at all.
pub fn named_program_fix(started: bool) -> String {
    let var = PROGRAM_VAR;
    let what = if started {
        "fix or reinstall"
    } else {
        "install"
    };
    format!(
        "{what} `{DEFAULT_PROGRAM}` and point {var} at it, or set {var}=off to run without a sandbox"
    )
}

/// What `paja run --check` suggests on the host, chosen for `why`, when unattended runs
/// may start there.
pub fn host_allowed_fix(why: Why) -> String {
    match why {
        Why::Off => format!(
            "unset {PROGRAM_VAR} to use `{DEFAULT_PROGRAM}` when it is installed (see docs/setup.md)"
        ),
        _ => format!("install `{DEFAULT_PROGRAM}`, which Paja then uses (see docs/setup.md)"),
    }
}

/// [`chosen`], with a detected `sbx` [`probe`]d first: one that is installed but doesn't work
/// is an error that names the fix, never a silent fall back to the host. Neither is an `sbx`
/// that this process detected before and that has left `PATH` since. A `bwrap` that fails its
/// probe before this process used it puts the run on the host, saying why
/// ([`Why::BwrapFailed`]); one that worked earlier in this process, or that a parent chose, is
/// an error.
pub fn choose() -> Result<Choice> {
    use std::sync::atomic::Ordering;
    let choice = chosen();
    let program = choice.program.clone();
    let choice = match (program.as_deref(), choice.why) {
        (Some(program), Why::Detected) => {
            probe(program)?;
            DETECTED_ONCE.store(true, Ordering::Relaxed);
            choice
        }
        (Some(program), Why::Bwrap) => match native::probe(program) {
            Ok(()) => {
                BWRAP_ONCE.store(true, Ordering::Relaxed);
                choice
            }
            Err(cause) if BWRAP_ONCE.load(Ordering::Relaxed) || PINNED.get().is_some() => {
                bail!("{}", native::lost(program, &cause))
            }
            Err(cause) => Choice {
                program: None,
                why: Why::BwrapFailed,
                cause: Some(cause),
            },
        },
        (None, Why::NotFound) if detected_earlier() => bail!("{}", lost_sbx()),
        (None, Why::NotFound | Why::BwrapFailed) if BWRAP_ONCE.load(Ordering::Relaxed) => {
            bail!("{}", native::lost("bwrap", "it is no longer on PATH"))
        }
        _ => choice,
    };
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
    format!(
        "Start Docker Desktop (the engine `sbx` needs) and run again; if the repository's sandbox \
         (`{program} ls` lists them) isn't signed in, run `{program} secret set anthropic`, or \
         `{program} exec -it <sandbox> claude` and type `/login`; or set {PROGRAM_VAR}=off to run \
         on the host, behind the deny-list hook only"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_sandbox_runs_a_setup_script() {
        let choice = |program: Option<&str>, why| super::Choice {
            program: program.map(str::to_string),
            why,
            cause: None,
        };
        assert!(choice(Some("sbx"), super::Why::Detected).runs_setup());
        assert!(choice(Some("sbx"), super::Why::Set).runs_setup());
        assert!(!choice(Some("bwrap"), super::Why::Bwrap).runs_setup());
        assert!(!choice(None, super::Why::Off).runs_setup());
    }

    use super::*;

    #[test]
    fn a_run_nobody_confirms_starts_on_the_host_only_when_the_person_allowed_it() {
        use UnattendedHost::{Allow, Refuse};
        for why in ALL_WHYS {
            for setting in [Refuse, Allow] {
                // Confirmed, the person decided for this run.
                assert_eq!(may_start(true, why, setting), Ok(()), "{why:?} {setting:?}");
                let unconfirmed = may_start(false, why, setting);
                // `bwrap` confines the checks, not the agents: still the person's leave.
                let host = !matches!(why, Why::Set | Why::Detected);
                if host && setting == Refuse {
                    let err = unconfirmed.unwrap_err();
                    assert!(err.contains("Docker Sandboxes (`sbx`)"), "{err}");
                    assert!(
                        err.contains("paja settings set unattended-host allow"),
                        "{err}"
                    );
                    assert_eq!(err.contains("unset PAJA_SBX"), why == Why::Off, "{err}");
                    assert_eq!(err.contains("checks only"), why == Why::Bwrap, "{err}");
                } else {
                    assert_eq!(unconfirmed, Ok(()), "{why:?} {setting:?}");
                }
            }
        }
        assert_eq!(UnattendedHost::default(), Refuse);
    }

    #[test]
    fn a_failed_bwrap_says_why_the_run_is_on_the_host() {
        let failed = Choice {
            program: None,
            why: Why::BwrapFailed,
            cause: Some("user namespaces are restricted".into()),
        };
        let said = failed.describe();
        assert!(
            said.contains("`bwrap` doesn't work here: user namespaces are restricted"),
            "{said}"
        );
        let native = Choice {
            program: Some("/usr/bin/bwrap".into()),
            why: Why::Bwrap,
            cause: None,
        };
        let said = native.describe();
        assert!(
            said.contains("Vasara's checks in a `bwrap` sandbox"),
            "{said}"
        );
        assert!(said.contains("PAJA_BWRAP=off"), "{said}");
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
        let choice = |program: Option<&str>, why| Choice {
            program: program.map(String::from),
            why,
            cause: None,
        };
        let choices = [
            choice(Some("/opt/bin/sbx"), Why::Detected),
            choice(Some(r"C:\Tools\sbx.exe"), Why::Set),
            choice(Some("/usr/bin/bwrap"), Why::Bwrap),
            choice(None, Why::NotFound),
            choice(None, Why::Off),
            choice(None, Why::BwrapFailed),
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
            "bwrap",
            "not_found:sbx",
            "bwrap_failed:/usr/bin/bwrap",
        ] {
            assert_eq!(parse_passed(bad), None, "{bad}");
        }
    }
}
