//! Where verdicts and the owner's approvals are kept: in the git directory every worktree
//! shares, `leima/verdicts/<commit>/` a file a verdict and `leima/approvals/<commit>/` a file an
//! approval (`owner.json`, `boundary.json`). Nothing here is ever rewritten: a verdict that
//! doesn't count is kept, and why is told when it is read.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{Recorder, Said, Verdict};
use crate::git;

/// The owner's approval of one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub commit: String,
    /// An approval of the change at the safety boundary (`--boundary`), not of the change.
    pub boundary: bool,
    /// When it was given, in seconds since the Unix epoch.
    pub at: u64,
}

fn verdicts_dir(common: &Path, commit: &str) -> PathBuf {
    common.join("leima").join("verdicts").join(commit)
}

fn approvals_dir(common: &Path, commit: &str) -> PathBuf {
    common.join("leima").join("approvals").join(commit)
}

/// `leima review`: the verdict `said` on the commit `rev` of the checkout `repo`, from the session
/// the hook's ticket for `args` (the command's words after `leima`) names, at `now`.
pub fn give(repo: &Path, args: &[String], said: Said, rev: &str, now: u64) -> Result<Verdict> {
    let commit = git::commit_of(repo, rev)?;
    let common = git::common_dir(repo)?;
    // The worktree, resolved as the hook resolves the root it leaves on a ticket.
    let top = git::stdout_of(
        repo,
        &["rev-parse", "--path-format=absolute", "--show-toplevel"],
    )?;
    let root = crate::hook::resolve(Path::new(&top));
    let ticket = crate::ticket::take(&common, &root, args, now)?;
    let verdict = Verdict {
        commit,
        session: ticket.session,
        harness: ticket.harness,
        maker: ticket.harness.maker(),
        said,
        at: now,
        by: Recorder::Session,
    };
    record(&common, &verdict)?;
    Ok(verdict)
}

/// Keep `verdict` in the git directory `common`, beside every earlier one.
pub fn record(common: &Path, verdict: &Verdict) -> Result<()> {
    let dir = verdicts_dir(common, &verdict.commit);
    let text = serde_json::to_string(verdict)?;
    for n in 0..100 {
        let name = format!("{}-{}-{n}.json", verdict.at, verdict.session);
        if write_new(&dir, &name, &text)? {
            return Ok(());
        }
    }
    bail!(
        "{} holds a hundred verdicts of session {} from one second; run it again",
        dir.display(),
        verdict.session
    )
}

/// `leima approve`: the owner's approval of the commit `rev` of the checkout `repo` (of its
/// boundary change when `boundary`), at `now`. Who may run it is decided before it is called.
pub fn approve(repo: &Path, rev: &str, boundary: bool, now: u64) -> Result<Approval> {
    let commit = git::commit_of(repo, rev)?;
    let common = git::common_dir(repo)?;
    let approval = Approval {
        commit,
        boundary,
        at: now,
    };
    let dir = approvals_dir(&common, &approval.commit);
    let name = if boundary {
        "boundary.json"
    } else {
        "owner.json"
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_string(&approval)?)
        .with_context(|| format!("writing {}; check that it is writable", path.display()))?;
    Ok(approval)
}

/// Write `text` to a new file `name` in `dir`; false when one is there already.
fn write_new(dir: &Path, name: &str, text: &str) -> Result<bool> {
    use std::io::Write;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(name);
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            file.write_all(text.as_bytes()).with_context(|| {
                format!("writing {}; check that it is writable", path.display())
            })?;
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(err)
            .with_context(|| format!("creating {}; check that it is writable", path.display())),
    }
}

/// The JSON files in `dir`, each read as a `T`, oldest name first; none when it is missing.
fn read_all<T: serde::de::DeserializeOwned>(dir: &Path) -> Result<Vec<T>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err).with_context(|| format!("reading {}", dir.display())),
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            serde_json::from_str(&text).with_context(|| {
                format!(
                    "reading {}: it is not a record Leima wrote; move it aside",
                    path.display()
                )
            })
        })
        .collect()
}

/// Every verdict on `commit` in the git directory `common`.
pub(super) fn verdicts(common: &Path, commit: &str) -> Result<Vec<Verdict>> {
    read_all(&verdicts_dir(common, commit))
}

/// The owner's approvals of `commit` in the git directory `common`.
pub(super) fn approvals(common: &Path, commit: &str) -> Result<Vec<Approval>> {
    read_all(&approvals_dir(common, commit))
}
