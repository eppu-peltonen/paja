//! The tamper lock's proof, and what only a checkout that has it may use.

use std::path::{Path, PathBuf};

use leima::forge::GhForge;

use crate::home::Home;

/// Proof that the tamper lock allowed git and gh in a repository. Only [`super::untampered`] makes
/// one, and Ahjo's and Jono's git and gh helpers take it, so a new command can't run them
/// there without the check.
pub struct Untampered {
    pub(super) key: String,
    pub(super) path: PathBuf,
}

impl Untampered {
    /// The repository's key (see [`super::repo_key`]).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The path the check was made for, where gh runs.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The forge of this checkout, `gh` run in it, writing long bodies in `home`'s `tmp`: only
    /// a checkout the tamper check passed gets one.
    pub fn forge(&self, home: &Home) -> GhForge<'_> {
        GhForge::new(&self.path, home.tmp())
    }
}
