//! The kinds of place agents and checks run, as the event log and the run's summary name them.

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

    /// The run's summary line about it, where `agent_sandbox` says whether Claude Code's sandbox
    /// confines the agents' own commands ([`super::agent_reach`]).
    pub fn summary(self, agent_sandbox: bool) -> &'static str {
        match (self, agent_sandbox) {
            (Backend::Sandbox, _) => "sandbox: in use",
            (Backend::Native, false) => {
                "sandbox: checks only (bwrap); agents run as this user under the deny-list hook"
            }
            (Backend::Native, true) => {
                "sandbox: checks (bwrap); agent commands: sandboxed (Claude Code's sandbox), and \
                 the agents' file tools run as this user under the deny-list hook"
            }
            (Backend::Host, false) => {
                "no sandbox: agents and the checks run as this user, with this user's files and \
                 sign-ins, and the deny-list hook is a guardrail, not a sandbox"
            }
            (Backend::Host, true) => {
                "no sandbox for the checks: they run as this user, with this user's files and \
                 sign-ins; agent commands: sandboxed (Claude Code's sandbox), and the agents' file \
                 tools run as this user under the deny-list hook"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_says_when_agent_commands_are_sandboxed() {
        for backend in [Backend::Native, Backend::Host] {
            assert!(backend.summary(true).contains("agent commands: sandboxed"));
            assert!(!backend.summary(false).contains("agent commands"));
        }
        assert_eq!(
            Backend::Sandbox.summary(true),
            Backend::Sandbox.summary(false)
        );
    }
}
