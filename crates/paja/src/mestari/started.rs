//! The errors a run stops with before any pass runs, because of how it was started: the host it
//! may not run on, a confirmation the person didn't give, a mistake in its arguments. They go to
//! whoever started the run, so no notice goes out for them ([`is_mistake`]).

/// A run nobody confirms would run on the host, and the person hasn't allowed that (the
/// `unattended-host` setting): a mistake waiting can't get past, so a loop or a pool stops on
/// it (`is_fatal`) and nothing is claimed.
#[derive(Debug)]
pub struct HostRefused(pub(super) String);

impl std::fmt::Display for HostRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HostRefused {}

/// The person did not confirm the run, so nothing was started.
#[derive(Debug)]
pub struct Declined;

impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not confirmed; nothing was started (pass --yes to skip the question)")
    }
}

impl std::error::Error for Declined {}

/// A mistake in how `paja run` was started (a `--repo` that isn't a directory, an `--item`
/// that isn't queued): the error goes to whoever started it (the person's terminal, or the pool
/// that started a worker), so no notice goes out for it.
#[derive(Debug)]
pub struct Mistake(pub(super) String);

impl std::fmt::Display for Mistake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Mistake {}

/// Whether `err` comes from how the run was started, not from a pass that ran: a [`Mistake`]
/// or a run the person [`Declined`].
pub fn is_mistake(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|e| e.is::<Mistake>() || e.is::<Declined>() || e.is::<HostRefused>())
}
