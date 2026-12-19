//! Kaava, a repository's standard: the checks, the quick checks, the structure rules, the
//! protected names, the high-risk and boundary paths and the programs agents may run. It is
//! read from one commit (the default branch's, never a branch under review), in `.leima/` or,
//! when the commit has no `.leima/`, in `.paja/`. [`read`] is the one reader; each file's
//! format is decided here or, for the hook's own files, in [`crate::hook`].

pub mod glob;
mod risk;
pub mod structure;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;

pub use risk::{boundary_touched, is_high_risk, names_part};

use crate::git;
use crate::hook::Commands;

/// The folder a commit keeps its standard in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Folder {
    #[serde(rename = ".leima")]
    Leima,
    #[serde(rename = ".paja")]
    Paja,
}

impl Folder {
    pub const ALL: [Folder; 2] = [Folder::Leima, Folder::Paja];

    pub fn name(self) -> &'static str {
        match self {
            Folder::Leima => ".leima",
            Folder::Paja => ".paja",
        }
    }
}

/// One file of the standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum File {
    /// Vasara's checks: one shell command per line. Missing: none.
    Checks,
    /// The checks cheap enough to run each time a builder stops. Missing: none.
    Quick,
    /// The structure rules ([`structure`]). Missing: none.
    Structure,
    /// Names no agent may write ([`crate::hook::parse_protected`]). Missing: Rust's.
    Protected,
    /// Path prefixes that make a change high risk ([`is_high_risk`]). Missing: none.
    HighRisk,
    /// The safety boundary's path prefixes ([`boundary_touched`]). Missing: none.
    Boundary,
    /// The programs agents may run besides local git ([`Commands`]). Missing: `cargo`.
    Commands,
}

impl File {
    pub const ALL: [File; 7] = [
        File::Checks,
        File::Quick,
        File::Structure,
        File::Protected,
        File::HighRisk,
        File::Boundary,
        File::Commands,
    ];

    /// The file's name in the folder.
    pub fn name(self) -> &'static str {
        match self {
            File::Checks => "checks",
            File::Quick => "quick",
            File::Structure => "structure",
            File::Protected => "protected",
            File::HighRisk => "high-risk",
            File::Boundary => "boundary",
            File::Commands => "commands",
        }
    }

    /// The file's path in `folder`, from the top of the tree.
    pub fn path_in(self, folder: Folder) -> String {
        format!("{}/{}", folder.name(), self.name())
    }

    /// Every path the file can have, in either folder: a change to one edits the standard.
    pub fn paths() -> Vec<String> {
        Folder::ALL
            .iter()
            .flat_map(|&folder| File::ALL.map(|file| file.path_in(folder)))
            .collect()
    }
}

/// A repository's standard as one commit has it. Each file missing at that commit holds its
/// default ([`File`] says which).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kaava {
    /// The commit it was read from.
    pub commit: String,
    /// The folder it was read from: `.leima` when the commit has one, else `.paja`.
    pub folder: Folder,
    /// The files the commit has; every other holds its default.
    pub found: Vec<File>,
    pub checks: Vec<String>,
    pub quick: Vec<String>,
    pub structure: Vec<structure::Rule>,
    pub protected: Vec<String>,
    pub high_risk: Vec<String>,
    pub boundary: Vec<String>,
    pub commands: Commands,
}

impl Kaava {
    /// Where `file` is, or would be, in this standard's folder.
    pub fn path(&self, file: File) -> String {
        file.path_in(self.folder)
    }

    /// Whether the commit has `file`, rather than its default.
    pub fn has(&self, file: File) -> bool {
        self.found.contains(&file)
    }

    /// Each file as `leima kaava` shows it: where it was read from and what it holds.
    pub fn shown(&self) -> Vec<Shown> {
        File::ALL
            .iter()
            .map(|&file| {
                let holds = match file {
                    File::Checks => serde_json::to_value(&self.checks),
                    File::Quick => serde_json::to_value(&self.quick),
                    File::Structure => serde_json::to_value(&self.structure),
                    File::Protected => serde_json::to_value(&self.protected),
                    File::HighRisk => serde_json::to_value(&self.high_risk),
                    File::Boundary => serde_json::to_value(&self.boundary),
                    File::Commands => serde_json::to_value(&self.commands),
                };
                Shown {
                    file,
                    path: self.path(file),
                    found: self.has(file),
                    holds: holds.unwrap_or_default(),
                }
            })
            .collect()
    }
}

/// One file of the standard as `leima kaava` shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    pub file: File,
    /// Where it is read from.
    pub path: String,
    /// Whether the commit has it; when not, it holds its default.
    pub found: bool,
    pub holds: serde_json::Value,
}

/// The standard at `commit` (a commit id or a ref name) of the repository at `repo`. Errors
/// name the commit as `on` (a branch name, say). A missing file holds its default; a file that
/// can't be read or parsed is an error naming it and its line. A commit with standard files in
/// both `.leima/` and `.paja/` is an error, since which is meant can't be told.
pub fn read(repo: &Path, commit: &str, on: &str) -> Result<Kaava> {
    let commit = git::commit_of(repo, commit)
        .with_context(|| format!("reading the standard on {on} in {}", repo.display()))?;
    let folder = folder_of(repo, &commit, on)?;
    let mut found = Vec::new();
    let mut text = |file: File| -> Result<Option<String>> {
        let path = file.path_in(folder);
        let text = git::show_at(repo, &commit, &path)
            .with_context(|| format!("reading {path} on {on}"))?;
        if text.is_some() {
            found.push(file);
        }
        Ok(text)
    };
    let checks = lines(&text(File::Checks)?.unwrap_or_default());
    let quick = lines(&text(File::Quick)?.unwrap_or_default());
    let structure = structure::parse(
        &text(File::Structure)?.unwrap_or_default(),
        &File::Structure.path_in(folder),
        on,
    )?;
    let at = |file: File| format!("{} on {on}", file.path_in(folder));
    let protected = crate::hook::parse_protected(text(File::Protected)?.as_deref())
        .with_context(|| at(File::Protected))?;
    let high_risk = lines(&text(File::HighRisk)?.unwrap_or_default());
    let boundary = lines(&text(File::Boundary)?.unwrap_or_default());
    let commands =
        Commands::parse(text(File::Commands)?.as_deref()).with_context(|| at(File::Commands))?;
    Ok(Kaava {
        commit,
        folder,
        found,
        checks,
        quick,
        structure,
        protected,
        high_risk,
        boundary,
        commands,
    })
}

/// The folder the standard at `commit` is in: `.leima/` when the commit has it, else `.paja/`.
/// Standard files in both is an error that says to move them.
fn folder_of(repo: &Path, commit: &str, on: &str) -> Result<Folder> {
    let leima = git::names_in(repo, commit, Folder::Leima.name())?;
    if leima.is_empty() {
        return Ok(Folder::Paja);
    }
    let paja = git::names_in(repo, commit, Folder::Paja.name())?;
    let both: Vec<String> = File::ALL
        .iter()
        .filter(|file| paja.iter().any(|name| name == file.name()))
        .map(|file| file.path_in(Folder::Paja))
        .collect();
    if !both.is_empty() {
        bail!(
            "{on} has both .leima/ and the standard in .paja/ ({}); move those files into \
             .leima/ (`git mv`) and commit, so the standard is read from one folder",
            both.join(", ")
        );
    }
    Ok(Folder::Leima)
}

/// Non-empty lines that are not `#` comments, trimmed.
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}
