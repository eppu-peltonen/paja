//! The record of Huolto's problems at the edge: what a run's record step writes to the log,
//! `paja huolto status` and `paja huolto close`. The record's rules are `record.rs`'s.

use std::path::Path;

use anyhow::{anyhow, Result};

use super::axes;
use super::origin;
use super::record::{self, At, Closed, Decided, HuoltoStatus};
use crate::home::Home;
use crate::jono;

/// Record what a run decided (`huolto.found`, `huolto.seen`, `huolto.gone`), holding the home's
/// lock, so each new problem's id is minted once. Each new problem carries the commit that
/// brought its locus in, blamed in the checkout at `repo` before the lock is taken.
pub(super) fn write(home: &Home, repo: &Path, at: &At, decided: &Decided) -> Result<()> {
    let introduced = origin::introduced(repo, at.base, &decided.new);
    let lock = home.lock()?;
    let log = home.events();
    let record = record::replay(&log.read_all()?, at.repo);
    for (kind, data) in record::written(&record, at, decided, &introduced) {
        log.append(&lock, kind, data)?;
    }
    Ok(())
}

/// `paja huolto status`: each axis's open problems and last measures in the repository checked
/// out at `repo`, replayed from the log, or only `axis`'s. Without `axis`, every axis its
/// default branch declares is listed, each recorded one after them.
pub fn huolto_status(home: &Home, repo: &Path, axis: Option<&str>) -> Result<HuoltoStatus> {
    let repo = std::path::absolute(repo)?;
    let name = jono::repo_name(home, &repo)?;
    let declared: Vec<String> = match axis {
        Some(_) => Vec::new(),
        None => {
            let ok = crate::ahjo::untampered(home, &repo)?;
            let axes = axes::on_default_branch(&ok)?;
            axes.into_iter().map(|a| a.slug).collect()
        }
    };
    let events = home.events().read_all()?;
    Ok(record::replay(&events, &name).status(axis, &declared))
}

/// `paja huolto close`: close the open problem `id` of the repository checked out at `repo` by
/// hand, with why, as `huolto.closed`. A later run that finds it again reopens it.
pub fn huolto_close(home: &Home, repo: &Path, id: &str, note: &str) -> Result<Closed> {
    let name = jono::repo_name(home, &std::path::absolute(repo)?)?;
    let lock = home.lock()?;
    let log = home.events();
    let record = record::replay(&log.read_all()?, &name);
    let (kind, closed) = record.close(id, note).map_err(|why| anyhow!(why))?;
    log.append(&lock, kind, serde_json::to_value(&closed)?)?;
    Ok(closed)
}
