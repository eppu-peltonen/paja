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

    /// What `file` holds, as `leima kaava --json` shows it: the one place a file of the
    /// standard is mapped to its field.
    pub fn holds(&self, file: File) -> serde_json::Value {
        let value = match file {
            File::Checks => serde_json::to_value(&self.checks),
            File::Quick => serde_json::to_value(&self.quick),
            File::Structure => serde_json::to_value(&self.structure),
            File::Protected => serde_json::to_value(&self.protected),
            File::HighRisk => serde_json::to_value(&self.high_risk),
            File::Boundary => serde_json::to_value(&self.boundary),
            File::Commands => serde_json::to_value(&self.commands),
        };
        value.unwrap_or_default()
    }

    /// How many entries `file` holds: its commands, rules, names or prefixes, and for the
    /// commands file the programs the builder may run (one a line).
    pub fn entries(&self, file: File) -> usize {
        match self.holds(file) {
            serde_json::Value::Array(items) => items.len(),
            serde_json::Value::Object(roles) => roles
                .get("builder")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len),
            _ => 0,
        }
    }

    /// Each file as `leima kaava` shows it: where it was read from and what it holds.
    pub fn shown(&self) -> Vec<Shown> {
        File::ALL
            .iter()
            .map(|&file| {
                let holds = self.holds(file);
                Shown {
                    file,
                    path: self.path(file),
                    found: self.has(file),
                    holds,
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

/// Why the standard at a commit couldn't be read: the file at fault, when one file is, and
/// what is wrong with it.
#[derive(Debug)]
pub struct Unreadable {
    /// The file to fix (`.paja/protected`), None when the fault is no one file's (the commit,
    /// or the standard in both folders).
    pub path: Option<String>,
    error: anyhow::Error,
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.error)
    }
}

impl std::error::Error for Unreadable {}

/// The standard at `commit` (a commit id or a ref name) of the repository at `repo`. Errors
/// name the commit as `on` (a branch name, say). A missing file holds its default; a file that
/// can't be read or parsed is an error naming it and its line. A commit with standard files in
/// both `.leima/` and `.paja/` is an error, since which is meant can't be told.
pub fn read(repo: &Path, commit: &str, on: &str) -> Result<Kaava, Unreadable> {
    let whole = |error| Unreadable { path: None, error };
    let commit = git::commit_of(repo, commit)
        .with_context(|| format!("reading the standard on {on} in {}", repo.display()))
        .map_err(whole)?;
    let folder = folder_of(repo, &commit, on).map_err(whole)?;
    let at = At {
        repo,
        commit: &commit,
        folder,
        on,
    };
    let mut found = Vec::new();
    let listed = |text: Option<&str>, _: &str| Ok(lines(text.unwrap_or_default()));
    let checks = at.part(File::Checks, &mut found, listed)?;
    let quick = at.part(File::Quick, &mut found, listed)?;
    let structure = at.part(File::Structure, &mut found, |text, path| {
        structure::parse(text.unwrap_or_default(), path, on)
    })?;
    let protected = at.part(File::Protected, &mut found, |text, path| {
        crate::hook::parse_protected_in(text, path).with_context(|| format!("on {on}"))
    })?;
    let high_risk = at.part(File::HighRisk, &mut found, listed)?;
    let boundary = at.part(File::Boundary, &mut found, listed)?;
    let commands = at.part(File::Commands, &mut found, |text, path| {
        Commands::parse_in(text, path).with_context(|| format!("on {on}"))
    })?;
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

/// Where [`read`] reads the files of one standard from.
struct At<'a> {
    repo: &'a Path,
    commit: &'a str,
    folder: Folder,
    on: &'a str,
}

impl At<'_> {
    /// `file` as `parse` reads its text (None when missing) at its path, noting in `found`
    /// that the commit has it. Any fault is that file's.
    fn part<T>(
        &self,
        file: File,
        found: &mut Vec<File>,
        parse: impl FnOnce(Option<&str>, &str) -> Result<T>,
    ) -> Result<T, Unreadable> {
        let path = file.path_in(self.folder);
        let read = git::show_at(self.repo, self.commit, &path)
            .with_context(|| format!("reading {path} on {}", self.on))
            .and_then(|text| {
                if text.is_some() {
                    found.push(file);
                }
                parse(text.as_deref(), &path)
            });
        read.map_err(|error| Unreadable {
            path: Some(path),
            error,
        })
    }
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
