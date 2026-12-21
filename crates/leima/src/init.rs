//! `leima init`: set a repository up for Leima without the factory. In the worktree, on a new
//! branch when the default branch is checked out, it writes what is missing of the standard
//! (in `.leima/`, or nothing when `.paja/` holds one already), the harness's hook settings
//! (merged), the CI workflow that runs `leima check`, and a section in the instructions file.
//! It commits and pushes nothing, and a second run changes nothing. [`plan`] decides from what
//! is there; [`init`] reads and writes.

pub mod instructions;
pub mod settings;
pub mod workflow;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::git;
use crate::kaava::{File, Folder};
use crate::stacks::{self, files, Stack};

/// The release the workflow `leima init` writes installs: this `leima`'s own version. The
/// release is tagged and named by `paja`'s version, which a test in Paja holds equal to it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The branch `leima init` makes when the default branch is checked out.
pub const BRANCH: &str = "leima/init";

/// How a file came to be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Created,
    /// Added to what the file held, which is kept.
    Merged,
}

/// One file to write: its path from the top of the tree and its whole new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub text: String,
    pub how: How,
}

/// What [`plan`] decides from: the stacks found, and what the worktree holds at each path
/// [`paths`] names (None when missing).
pub struct There<'a> {
    pub stacks: &'a [Stack],
    /// The worktree has a `.paja/` folder, whose standard is left as it is.
    pub paja: bool,
    pub files: &'a BTreeMap<String, Option<String>>,
}

/// The folder the standard is in: `.paja/` when the repository has one, else `.leima/`.
fn folder(paja: bool) -> Folder {
    if paja {
        Folder::Paja
    } else {
        Folder::Leima
    }
}

/// Every path [`plan`] reads.
pub fn paths(paja: bool) -> Vec<String> {
    let mut paths: Vec<String> = File::ALL.map(|f| f.path_in(folder(paja))).to_vec();
    paths.extend([settings::PATH.into(), workflow::PATH.into()]);
    paths.extend(instructions::NAMES.map(String::from));
    paths
}

/// The text of each file of the standard, by its path in `folder`.
fn standard(stacks: &[Stack], folder: Folder) -> Vec<(String, String)> {
    let found = files::Found::of(stacks);
    let shaped: Vec<(&str, &stacks::Shape)> = stacks
        .iter()
        .filter_map(|s| Some((s.dir.as_str(), stacks::shape_of(&s.file)?)))
        .collect();
    let entries = found.high_risk.iter().chain(&found.protected);
    [
        (File::Checks, files::checks_file(&found.checks)),
        (File::Quick, files::quick_file(&found.checks, folder)),
        (File::Structure, stacks::structure_file(&shaped)),
        (
            File::Protected,
            files::protected_file(&found.protected, folder),
        ),
        (
            File::HighRisk,
            files::high_risk_file(folder, entries.map(String::as_str)),
        ),
        (File::Boundary, files::boundary_file(folder)),
        (File::Commands, files::commands_file(&found.commands)),
    ]
    .into_iter()
    .map(|(file, text)| (file.path_in(folder), text))
    .collect()
}

/// What to write, by what is there: each file of the standard that is missing (none when
/// `.paja/` holds the standard), the hooks merged into the settings, the workflow when it is
/// missing, and the section in the first instructions file there (else a new `CLAUDE.md`).
pub fn plan(there: &There, version: &str) -> Result<Vec<Change>> {
    let have = |path: &str| there.files.get(path).cloned().flatten();
    let mut changes = Vec::new();
    let mut create = |path: String, text: String| {
        if have(&path).is_none() {
            changes.push(Change {
                path,
                text,
                how: How::Created,
            });
        }
    };
    if !there.paja {
        for (path, text) in standard(there.stacks, Folder::Leima) {
            create(path, text);
        }
    }
    let setup: String = there.stacks.iter().map(|s| s.setup.as_str()).collect();
    create(workflow::PATH.into(), workflow::text(version, &setup));
    let merged = |path: &str, text: Option<String>| {
        text.map(|text| Change {
            path: path.to_string(),
            how: if have(path).is_some() {
                How::Merged
            } else {
                How::Created
            },
            text,
        })
    };
    let existing = have(settings::PATH);
    changes.extend(merged(
        settings::PATH,
        settings::with_hooks(existing.as_deref())?,
    ));
    let named = instructions::NAMES
        .iter()
        .find(|name| have(name).is_some())
        .unwrap_or(&instructions::NAMES[0]);
    let existing = have(named);
    changes.extend(merged(
        named,
        instructions::with_section(existing.as_deref()),
    ));
    Ok(changes)
}

/// What `leima init` did.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The branch the files are on.
    pub branch: String,
    /// The folder the standard is in.
    pub folder: Folder,
    /// The stacks the table recognised; none leaves the commands to the person.
    pub stacks: Vec<String>,
    pub written: Vec<Written>,
    /// What the person does next, in order.
    pub next: Vec<String>,
}

/// One file written.
#[derive(Debug, Clone, Serialize)]
pub struct Written {
    pub path: String,
    pub how: How,
}

/// Set the repository whose worktree is at `repo` up, as [`plan`] decides, for `leima` of
/// `version`.
/// The checkout is left on its branch when there is nothing to write.
pub fn init(repo: &Path, version: &str) -> Result<Report> {
    let top = std::path::PathBuf::from(git::stdout_of(repo, &["rev-parse", "--show-toplevel"])?);
    let current = git::stdout_of(&top, &["symbolic-ref", "-q", "--short", "HEAD"]).context(
        "the checkout is on no branch; check out the default branch and run `leima init` again",
    )?;
    let paja = top.join(Folder::Paja.name()).is_dir();
    let files = read_files(&top, paja)?;
    let stacks = stacks::detect(&top);
    let there = There {
        stacks: &stacks,
        paja,
        files: &files,
    };
    let changes = plan(&there, version)?;
    let branch = if changes.is_empty() {
        current
    } else {
        own_branch(&top, current)?
    };
    write(&top, &changes)?;
    Ok(Report {
        next: next_steps(&branch, stacks.is_empty(), folder(paja), changes.is_empty()),
        branch,
        folder: folder(paja),
        stacks: stacks.iter().map(|s| s.name.clone()).collect(),
        written: changes
            .into_iter()
            .map(|c| Written {
                path: c.path,
                how: c.how,
            })
            .collect(),
    })
}

/// What the worktree at `top` holds at each path [`plan`] reads, None when missing.
fn read_files(top: &Path, paja: bool) -> Result<BTreeMap<String, Option<String>>> {
    let mut files = BTreeMap::new();
    for path in paths(paja) {
        let text = match std::fs::read_to_string(top.join(&path)) {
            Ok(text) => Some(text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                return Err(err).with_context(|| format!("reading {path}; fix it and run again"))
            }
        };
        files.insert(path, text);
    }
    Ok(files)
}

/// Write each change in the worktree at `top`.
fn write(top: &Path, changes: &[Change]) -> Result<()> {
    for change in changes {
        let path = top.join(&change.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("making {}", parent.display()))?;
        }
        std::fs::write(&path, &change.text)
            .with_context(|| format!("writing {}; check it is writable", path.display()))?;
    }
    Ok(())
}

/// The branch the files go on: [`BRANCH`], made from the default branch when that is the
/// branch `current` checked out, else `current`.
fn own_branch(top: &Path, current: String) -> Result<String> {
    if current != git::default_branch_name(top)? {
        return Ok(current);
    }
    git::stdout_of(top, &["checkout", "-q", "-b", BRANCH]).with_context(|| {
        format!("making the branch {BRANCH}; check it out (`git checkout {BRANCH}`) or delete it")
    })?;
    Ok(BRANCH.to_string())
}

/// What the person does after `leima init`; with `nothing` written, only check the set-up.
fn next_steps(branch: &str, unknown: bool, folder: Folder, nothing: bool) -> Vec<String> {
    let doctor = "Run `leima doctor` on the default branch to check that the set-up holds";
    if nothing {
        return vec![doctor.to_string()];
    }
    let mut next = Vec::new();
    if unknown {
        next.push(format!(
            "No stack the built-in table knows was found: fill in the commands in {} and {}",
            File::Checks.path_in(folder),
            File::Commands.path_in(folder)
        ));
    }
    next.extend([
        format!("Review the files, commit them on {branch} and open a pull request"),
        "Merge it (the one merge `leima land` can't gate yet, since the standard isn't on the \
         default branch)"
            .to_string(),
        doctor.to_string(),
    ]);
    next
}

/// `leima init`'s report as text: what was written, and what comes next.
pub fn describe(report: &Report) -> String {
    let mut text = format!("On {}:", report.branch);
    if report.written.is_empty() {
        text.push_str(" nothing to write, the set-up is all there");
    }
    for written in &report.written {
        let how = match written.how {
            How::Created => "wrote",
            How::Merged => "added to",
        };
        text.push_str(&format!("\n  {how} {}", written.path));
    }
    text.push_str("\n\nNext:");
    for step in &report.next {
        text.push_str(&format!("\n  {step}"));
    }
    text
}

#[cfg(test)]
mod tests;
