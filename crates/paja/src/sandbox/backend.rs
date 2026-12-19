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
