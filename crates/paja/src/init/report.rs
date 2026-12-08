//! What `paja init` found and did, and the text it prints without `--json`.

use serde::Serialize;

use super::{Check, Debt, Dropped, Environment};

/// What was found in the repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detected {
    /// The stacks, such as `rust` or `node (pnpm)`. Empty when none is known.
    pub stacks: Vec<String>,
    /// The commands proposed for `.paja/checks`, each with where it came from.
    pub checks: Vec<Check>,
    /// The programs proposed for `.paja/commands`.
    pub commands: Vec<String>,
    /// Where each stack lives, and the toolchains and services the checks need.
    pub environment: Environment,
    /// What the agent proposed that Paja could not back up, and why.
    pub dropped: Vec<Dropped>,
    /// Why the built-in table was used instead of the agent, when it was because the agent could
    /// not run or answered badly (not when `--no-agent` was given).
    pub fallback: Option<String>,
}

/// What `paja init` did.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub repo: String,
    pub default_branch: String,
    pub branch: String,
    pub detected: Detected,
    /// The files the pull request adds or changes, relative to the repository.
    pub files: Vec<String>,
    /// How the repository is set up for CI, not what this run wrote (`files` says that; with
    /// `--force` a file already on the default branch is left out): `workflow` (a workflow that
    /// runs the checks), `existing` (the repository has workflows) or `none` (`.paja/ci`).
    pub ci: String,
    /// The labels created; one the repository already had is not listed.
    pub labels_created: Vec<String>,
    pub pull_request: String,
    /// What is already over the `.paja/structure` rules written; null when the default branch
    /// had the file, which is left alone.
    pub structure: Option<Debt>,
    /// Said to the person when the checks need filling in.
    pub note: Option<String>,
}

impl Report {
    /// The text `paja init` prints without `--json`.
    pub fn text(&self) -> String {
        let found = if self.detected.stacks.is_empty() {
            "no stack Paja knows".to_string()
        } else {
            self.detected
                .environment
                .stacks
                .iter()
                .map(|s| {
                    if s.dir == "." {
                        s.name.clone()
                    } else {
                        format!("{} ({})", s.name, s.dir)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let checks = if self.detected.checks.is_empty() {
            "none".to_string()
        } else {
            let commands: Vec<&str> = self
                .detected
                .checks
                .iter()
                .map(|c| c.command.as_str())
                .collect();
            commands.join("; ")
        };
        let mut text = format!(
            "detected: {found}\nchecks: {checks}\nwrote: {}\nci: {}\n",
            self.files.join(", "),
            self.ci
        );
        for item in &self.detected.dropped {
            text.push_str(&format!("dropped: {}: {}\n", item.item, item.reason));
        }
        if self.ci == "none" {
            text.push_str(
                "  the repository has no CI; `.paja/ci` says `none` (use --ci to add a workflow)\n",
            );
        }
        if let Some(note) = &self.note {
            text.push_str(&format!("note: {note}\n"));
        }
        text.push_str(&format!(
            "pull request: {}\nPaja starts working once it is merged into {}.",
            self.pull_request, self.default_branch
        ));
        text
    }
}
