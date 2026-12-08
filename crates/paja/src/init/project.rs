//! `paja project start`: a new project's planning interview starts with the name and folder
//! checked by the rules `paja init --new` uses, so the project it plans can be made there.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use super::scaffold::{check_name, check_target};
use crate::home::Home;
use crate::mestari::interview::{self, Interview};

/// What `paja project start` and the `project_start` tool take.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct ProjectOptions {
    /// The project's name, checked as `paja init --new` checks it.
    pub name: String,
    /// The project's folder (default: NAME here); it must be empty or missing.
    #[arg(long)]
    pub dir: Option<PathBuf>,
    /// What the project is, in a few words.
    #[arg(long)]
    pub about: Option<String>,
    /// A spec file (Markdown, at most 60,000 characters) the interview reads.
    #[arg(long)]
    pub spec: Option<PathBuf>,
    /// A language or framework you prefer; repeat it for several.
    #[arg(long)]
    pub prefer: Vec<String>,
}

/// Check the name and the folder (relative to `cwd`) as `paja init --new` does, then start the
/// interview and run its first round.
pub fn start_project(home: &Home, cwd: &Path, options: ProjectOptions) -> Result<Interview> {
    check_name(&options.name)?;
    let dir = match &options.dir {
        Some(dir) => std::path::absolute(cwd.join(dir))?,
        None => cwd.join(&options.name),
    };
    check_target(&dir)?;
    let spec = options.spec.as_ref().map(|spec| cwd.join(spec));
    interview::start(
        home,
        interview::Start {
            name: &options.name,
            dir: &dir,
            about: options.about.as_deref(),
            spec: spec.as_deref(),
            prefer: &options.prefer,
        },
    )
}

/// The answers `paja project answer --answers <source>` reads: a file, or stdin for `-`.
pub fn read_answers(source: &str) -> Result<Value> {
    let text = if source == "-" {
        std::io::read_to_string(std::io::stdin()).context("reading the answers on stdin")?
    } else {
        std::fs::read_to_string(source)
            .with_context(|| format!("reading the answers file {source}; check the path"))?
    };
    serde_json::from_str(&text).with_context(|| {
        format!(
            "the answers in {source} are not JSON; give an object such as \
             {{\"q1\": {{\"accept\": true}}}}"
        )
    })
}
