//! What confines an agent's own shell commands on the host (`Native` and `Host`): Claude Code's
//! sandbox, on Linux (`bwrap` and `socat`) and macOS (its built-in sandbox). Native Windows has
//! none, and in Docker Sandboxes the sandbox itself is the boundary. This file decides where it
//! applies and what the commands may read; Claude Code's settings for it are Mestari's
//! (`mestari/agent/confine.rs`).

use std::path::PathBuf;

use super::{native, Backend, Choice, Why};

/// The operating systems Claude Code's sandbox is told apart on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    /// Windows, and anything else: no sandbox for an agent's commands.
    Other,
}

impl Platform {
    /// The platform this Paja was built for.
    pub fn this() -> Platform {
        if cfg!(target_os = "linux") {
            Platform::Linux
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Other
        }
    }

    /// The programs Claude Code's sandbox needs on `PATH` here.
    pub fn needs(self) -> &'static [&'static str] {
        match self {
            Platform::Linux => &[native::DEFAULT_PROGRAM, SOCAT],
            Platform::MacOs | Platform::Other => &[],
        }
    }

    /// [`Platform::needs`] as the person reads it: each program, with its package where that
    /// is named otherwise.
    pub fn needs_said(self) -> String {
        let said: Vec<String> = self
            .needs()
            .iter()
            .map(|program| match *program {
                native::DEFAULT_PROGRAM => format!("`{program}` ({})", native::PACKAGE),
                other => format!("`{other}`"),
            })
            .collect();
        said.join(" and ")
    }

    /// How to install what the sandbox needs here, when it needs anything.
    pub fn install(self) -> Option<String> {
        match self {
            Platform::Linux => Some(format!(
                "install {} (on Debian and Ubuntu: `sudo apt install bubblewrap {SOCAT}`)",
                self.needs_said()
            )),
            Platform::MacOs | Platform::Other => None,
        }
    }

    /// How the person runs the agents' commands unconfined here instead, when they can
    /// ([`confines`]).
    pub fn turned_off(self) -> Option<String> {
        match self {
            Platform::Linux => Some(format!(
                "set {}=off to run the agents' commands unconfined (and the checks too)",
                native::PROGRAM_VAR
            )),
            Platform::MacOs | Platform::Other => None,
        }
    }
}

/// The program Claude Code's sandbox relays the network through on Linux.
const SOCAT: &str = "socat";

/// Whether Claude Code's sandbox confines an agent's commands for `backend` on `platform`. On
/// Linux `bwrap_off` (`PAJA_BWRAP=off`, never to use `bwrap`) leaves them unconfined, as it does
/// Vasara's checks.
pub fn confines(backend: Backend, platform: Platform, bwrap_off: bool) -> bool {
    let on_host = matches!(backend, Backend::Native | Backend::Host);
    on_host
        && match platform {
            Platform::Linux => !bwrap_off,
            Platform::MacOs => true,
            Platform::Other => false,
        }
}

/// What an agent's commands may reach under Claude Code's sandbox, besides their worktree.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentReach {
    /// Where it runs: what the sandbox needs there, and how to install it or turn it off.
    pub platform: Platform,
    /// The person's home, which the commands may not read outside `readable` and their worktree.
    pub home: Option<PathBuf>,
    /// The toolchain and dependency folders in it they may read: the folders Vasara's checks
    /// under `bwrap` read, and cargo's programs.
    pub readable: Vec<PathBuf>,
    /// The token-shaped variables Paja strips, which the sandbox hides too.
    pub hidden_vars: &'static [&'static str],
    /// The repository's git directory, as spelled and with links resolved, which the commands
    /// may read and write (commits need it): found from the repository and checked when the run
    /// started (`git_dir.rs`), never from a worktree. Empty where no run started.
    pub git_dirs: Vec<PathBuf>,
}

/// The reach of an agent's commands under the sandbox in use, as it was fixed when the run
/// started ([`super::Sandbox::agent_reach`]), or `None` where Claude Code's sandbox doesn't
/// confine them.
pub fn agent_reach() -> Option<AgentReach> {
    super::current().agent_reach()
}

/// [`agent_reach`] for the place `choice` would start, for `paja run --check`.
pub fn agent_reach_for(choice: &Choice) -> Option<AgentReach> {
    let backend = match (&choice.program, choice.why) {
        (Some(_), Why::Bwrap) => Backend::Native,
        (Some(_), _) => Backend::Sandbox,
        (None, _) => Backend::Host,
    };
    reach_for(backend, Vec::new())
}

/// The reach for `backend` here, writing `git_dirs` (already checked), or `None` where Claude
/// Code's sandbox doesn't confine the agents' commands.
pub(super) fn reach_for(backend: Backend, git_dirs: Vec<PathBuf>) -> Option<AgentReach> {
    let off = native::is_off(crate::platform::env_os(native::PROGRAM_VAR));
    let platform = Platform::this();
    if !confines(backend, platform, off) {
        return None;
    }
    let mut readable: Vec<PathBuf> = crate::platform::toolchain_homes()[0]
        .iter()
        .map(|cargo| cargo.join("bin"))
        .collect();
    readable.extend(crate::platform::dependency_roots());
    Some(AgentReach {
        platform,
        home: crate::platform::home_dir(),
        readable,
        hidden_vars: &super::host::TOKENS,
        git_dirs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_codes_sandbox_confines_agents_on_the_host_on_linux_and_macos_only() {
        for backend in [Backend::Native, Backend::Host] {
            assert!(confines(backend, Platform::Linux, false));
            assert!(confines(backend, Platform::MacOs, false));
            assert!(!confines(backend, Platform::Other, false));
            // `PAJA_BWRAP=off` is about `bwrap`, which macOS doesn't use.
            assert!(!confines(backend, Platform::Linux, true));
            assert!(confines(backend, Platform::MacOs, true));
        }
        for platform in [Platform::Linux, Platform::MacOs, Platform::Other] {
            assert!(!confines(Backend::Sandbox, platform, false));
        }
        assert_eq!(Platform::Linux.needs(), ["bwrap", "socat"]);
    }

    #[test]
    fn the_fix_names_the_programs_their_install_and_the_way_to_turn_it_off() {
        let said = Platform::Linux.needs_said();
        assert_eq!(said, "`bwrap` (the bubblewrap package) and `socat`");
        let install = Platform::Linux.install().unwrap();
        assert!(
            install.contains(&said) && install.contains("apt install"),
            "{install}"
        );
        let off = Platform::Linux.turned_off().unwrap();
        assert!(off.contains("PAJA_BWRAP=off"), "{off}");
        // macOS has its sandbox built in, and no switch of Paja's turns it off.
        assert_eq!(Platform::MacOs.install(), None);
        assert_eq!(Platform::MacOs.turned_off(), None);
        assert_eq!(Platform::MacOs.needs_said(), "");
    }
}
