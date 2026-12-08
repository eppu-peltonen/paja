//! The repositories Paja knows and where their checkouts are: each sync's checkout
//! ([`EV_CHECKOUT`]), the newest existing one of a repository ([`known_checkouts`]), a
//! repository its forge renamed or moved, which a sync in the same folder notices
//! ([`record_renames`]), and one the person took off Paja's lists ([`remove`], [`removed`]).
//! How a rename is read is the log's ([`crate::events::repos`]).

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::env_name;
use super::events::{checkouts, Checkout, WorkEvent, EV_CHECKOUT};
use crate::events::repos::{Removed, Renamed, EV_REMOVED, EV_RENAMED};
use crate::events::Event;
use crate::forge::Forge;
use crate::home::Home;

/// Before a sync in the checkout at `top` imports anything: each other repository a sync
/// recorded a checkout of in this same folder that the forge now calls `name`, the checkout's
/// own repository, was renamed or moved to it (a change of letter case too). Each is recorded as
/// [`EV_RENAMED`], once, so its items, runs and settings read under `name` from then on, and so
/// does what a run already going writes under the old name. Only a rename the forge redirects is
/// found: a name it gives another repository now is that repository's. A name the forge can't
/// answer for (deleted, offline, signed out) is left as it is and asked about again by the next
/// sync, at the cost of one question each sync; this never fails the sync.
pub(super) fn record_renames(
    home: &Home,
    forge: &dyn Forge,
    name: &str,
    top: &Path,
) -> Result<Vec<Renamed>> {
    let events = home.events().read_all()?;
    let others: BTreeSet<String> = checkouts(&events)
        .filter(|c| c.repo != name && same_dir(Path::new(&c.path), top))
        .map(|c| c.repo)
        .collect();
    let mut renamed = Vec::new();
    for old in others {
        if !forge.current_name(&old).is_ok_and(|now| now == name) {
            continue;
        }
        let lock = home.lock()?;
        let log = home.events();
        // Another sync may have recorded it while the forge was asked: its checkout here then
        // reads under `name`.
        let still =
            checkouts(&log.read_all()?).any(|c| c.repo == old && same_dir(Path::new(&c.path), top));
        if !still {
            continue;
        }
        let rename = Renamed {
            from: old,
            to: name.to_string(),
        };
        log.append(&lock, EV_RENAMED, serde_json::to_value(&rename)?)?;
        renamed.push(rename);
    }
    Ok(renamed)
}

/// Take repository `repo` (`owner/name`, any letter case) off Paja's lists: Paja Desk's and
/// every list of all repositories' items ([`super::list_all`]). Recorded as [`EV_REMOVED`]; its
/// events stay, and any `work.*` event that names it later (a sync in its checkout) brings it
/// back. A repository the log has no work item or checkout of is an error, so a typo removes
/// nothing; one removed already is removed again without a second event.
pub fn remove(home: &Home, repo: &str) -> Result<RemoveReport> {
    let lock = home.lock()?;
    let log = home.events();
    let events = log.read_all()?;
    let Some(known) = events
        .iter()
        .filter(|e| e.kind.starts_with("work."))
        .filter_map(named)
        .find(|named| named.eq_ignore_ascii_case(repo))
    else {
        bail!(
            "Paja knows no repository {repo}: no sync recorded a work item or a checkout of it. \
             Give its name as `owner/name`, as Paja Desk's repository list shows it"
        );
    };
    let removal = Removed {
        repo: known.to_string(),
    };
    if !removed(&events).contains(&known.to_ascii_lowercase()) {
        log.append(&lock, EV_REMOVED, serde_json::to_value(&removal)?)?;
    }
    Ok(RemoveReport {
        repo: removal.repo,
        removed: true,
    })
}

/// What [`remove`] did, as `paja repo remove`, its MCP tool and Paja Desk return it:
/// `{repo, removed: true}`, `repo` spelled as Paja knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoveReport {
    pub repo: String,
    pub removed: bool,
}

/// The repositories the person removed ([`remove`]) and that no `work.*` event has named since,
/// in lower case.
pub fn removed(events: &[Event]) -> BTreeSet<String> {
    let mut gone = BTreeSet::new();
    for event in events {
        if let Some(removal) = Removed::read(event) {
            gone.insert(removal.repo.to_ascii_lowercase());
        } else if event.kind.starts_with("work.") {
            if let Some(repo) = named(event) {
                gone.remove(&repo.to_ascii_lowercase());
            }
        }
    }
    gone
}

/// The repository a `work.*` event names, if it names one.
fn named(event: &Event) -> Option<&str> {
    event.data.get("repo")?.as_str()
}

/// The top level of the checkout `path` is in (the nearest folder holding `.git`), so a sync
/// from a subdirectory names the same checkout as one from its root. Found from the path's own
/// spelling, not from git, so it compares equal to the path an environment records; `..` parts
/// are folded first, so `/a/b/../c` is `/a/c`.
pub(crate) fn checkout_top(path: &Path) -> Result<std::path::PathBuf> {
    let path = fold_parents(&std::path::absolute(path)?);
    Ok(path
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map_or_else(|| path.clone(), Path::to_path_buf))
}

/// `path` with each `..` part taking away the part before it, as a shell's `cd` does, without
/// asking the file system. A `..` at the root stays at the root.
pub(super) fn fold_parents(path: &Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut folded = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                if matches!(folded.components().next_back(), Some(Component::Normal(_))) {
                    folded.pop();
                }
            }
            Component::CurDir => {}
            other => folded.push(other),
        }
    }
    folded
}

/// Record that `path` is a checkout of `repo`, unless it is already the last one recorded and
/// the person didn't remove `repo` since ([`removed`]): recorded, it brings `repo` back. A path
/// that isn't UTF-8 can't be written to the log as text, so it isn't recorded: Paja Desk then
/// finds the checkout only by starting there.
pub(super) fn record_checkout(home: &Home, repo: &str, path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    let Some(text) = path.to_str() else {
        return Ok(());
    };
    let lock = home.lock()?;
    let log = home.events();
    let events = log.read_all()?;
    let last = checkouts(&events)
        .rev()
        .find(|checkout| checkout.repo == repo);
    // The same directory spelled another way (through a symlink, a Windows short name) is
    // not news either.
    let known = last.is_some_and(|checkout| same_dir(Path::new(&checkout.path), &path));
    if known && !removed(&events).contains(&repo.to_ascii_lowercase()) {
        return Ok(());
    }
    let (repo, path) = (repo.to_string(), text.to_string());
    WorkEvent::Checkout(Checkout { repo, path }).append(&log, &lock)?;
    Ok(())
}

/// The local checkout of `repo` (`owner/name`) that Paja last worked in: the checkout it last
/// synced in, or the repository an environment for one of its items was made from, newest
/// first, when it still exists. None when neither happened yet. For a front end that starts outside any
/// checkout, such as Paja Desk, so it can run the core's commands where `gh` finds `repo`.
pub fn known_checkout(home: &Home, repo: &str) -> Result<Option<std::path::PathBuf>> {
    Ok(known_checkouts(home, repo)?.into_iter().next())
}

/// Every checkout [`known_checkout`] could name for `repo`, newest first, each once: a caller
/// that finds the newest one stale (its remote changed) can try the next.
pub fn known_checkouts(home: &Home, repo: &str) -> Result<Vec<std::path::PathBuf>> {
    let events = home.events().read_all()?;
    let prefix = env_name(repo, 0);
    let prefix = prefix.strip_suffix('0').unwrap_or(&prefix);
    Ok(events
        .iter()
        .rev()
        .filter_map(|e| match e.kind.as_str() {
            EV_CHECKOUT => match WorkEvent::read(e) {
                Ok(Some(WorkEvent::Checkout(c))) if c.repo.eq_ignore_ascii_case(repo) => {
                    Some(std::path::PathBuf::from(c.path))
                }
                _ => None,
            },
            crate::ahjo::EV_CREATED => crate::ahjo::Env::deserialize(&e.data)
                .ok()
                .filter(|env| {
                    env.name
                        .strip_prefix(prefix)
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                })
                .map(|env| env.repo),
            _ => None,
        })
        .fold(
            Vec::new(),
            |mut kept: Vec<(std::path::PathBuf, std::path::PathBuf)>, path| {
                // Each directory once, however it was spelled: the newest spelling is kept. Each
                // spelling is resolved once; one that can't be is no directory now.
                if !kept.iter().any(|(known, _)| *known == path) {
                    if let Ok(resolved) = std::fs::canonicalize(&path) {
                        if resolved.is_dir() && !kept.iter().any(|(_, r)| *r == resolved) {
                            kept.push((path, resolved));
                        }
                    }
                }
                kept
            },
        )
        .into_iter()
        .map(|(path, _)| path)
        .collect())
}

/// Whether a sync recorded a checkout in `dir`, of any repository: a project made in `dir` was
/// added to Paja's repositories, connected to GitHub first.
pub fn checked_out_in(events: &[Event], dir: &Path) -> bool {
    checkouts(events).any(|checkout| same_dir(Path::new(&checkout.path), dir))
}

/// Whether `a` and `b` name the same directory: as resolved by the file system (symlinks,
/// Windows short names and letter case where it is ignored), or spelled alike when either
/// can't be resolved.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests;
