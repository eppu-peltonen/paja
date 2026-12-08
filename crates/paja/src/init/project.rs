//! `paja project`: a new project's planning interview starts with the name and folder checked by
//! the rules `paja init --new` uses, so the project it plans can be made there; the commands go
//! to `mestari::interview`, and `make` to `init/make.rs`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use super::make::{make_project, Made};
use super::scaffold::{check_name, check_target};
use crate::home::Home;
use crate::mestari::interview::{self, Interview, Unconnected};

/// `paja project`'s commands.
#[derive(Debug, Clone, clap::Subcommand)]
pub enum ProjectCommand {
    /// Start the interview for project NAME (checked as `init --new` checks it) and print its
    /// first round, with what the spec already answers. Needs --about, --spec or both.
    Start(ProjectOptions),
    /// Answer the open round with a JSON object from a file (or `-` for stdin): {"q1": {"accept":
    /// true}, "q2": {"pick": 1}, "q3": {"text": "..."}}, plus "rest": "recommend" and "changed":
    /// {"s1": "..."}. Prints the next round, or the plan when nothing is left open.
    Answer {
        name: String,
        #[arg(long, value_name = "FILE|-")]
        answers: String,
    },
    /// The interview as it stands, read from the log; no agent runs. Without NAME, the
    /// interview started last.
    Show { name: Option<String> },
    /// Make the planned project as `init --new` makes one for the plan's stacks, with
    /// `docs/plan.md`, `docs/spec.md` (the spec, unchanged) and a "What this is" paragraph at the
    /// top of `CLAUDE.md`, in one first commit on `main`. With --note, Mestari revises the plan
    /// as the note asks instead, and nothing is made.
    Make {
        name: String,
        /// What to change in the plan, in your words.
        #[arg(long)]
        note: Option<String>,
    },
    /// The projects made here that aren't added to Paja's repositories yet, newest first, each
    /// with its folder and the GitHub repository it was connected to (null before): connect one
    /// with `paja init --connect <owner/name> --repo <folder>`, add a connected one with `paja
    /// work sync --repo <folder>`.
    Unconnected,
}

/// What a `paja project` command prints: the interview, or what `make` did.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Project {
    Interview(Interview),
    Made(Made),
    Unconnected(Vec<Unconnected>),
}

impl Project {
    /// The text printed without `--json`.
    pub fn text(&self) -> String {
        match self {
            Project::Interview(interview) => interview.text(),
            Project::Made(made) => made.text(),
            Project::Unconnected(projects) if projects.is_empty() => {
                "every project made is connected to GitHub and added".to_string()
            }
            Project::Unconnected(projects) => projects
                .iter()
                .map(|p| match &p.connected {
                    Some(repo) => format!(
                        "{} in {}: connected to {repo}, not added; add it with `paja work sync \
                         --repo {}`",
                        p.name, p.dir, p.dir
                    ),
                    None => format!(
                        "{} in {}: connect it with `paja init --connect <owner/name> --repo {}`",
                        p.name, p.dir, p.dir
                    ),
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// Run `paja project`'s `command`, its paths relative to `cwd`.
pub fn project(home: &Home, cwd: &Path, command: &ProjectCommand) -> Result<Project> {
    Ok(match command {
        ProjectCommand::Start(options) => {
            Project::Interview(start_project(home, cwd, options.clone())?)
        }
        ProjectCommand::Answer { name, answers } => {
            Project::Interview(interview::answer(home, name, &read_answers(answers)?)?)
        }
        ProjectCommand::Show { name } => {
            Project::Interview(interview::show(home, name.as_deref())?)
        }
        ProjectCommand::Make { name, note } => {
            Project::Made(make_project(home, name, note.as_deref())?)
        }
        ProjectCommand::Unconnected => Project::Unconnected(interview::unconnected(home)?),
    })
}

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

/// The preferences in a line of text, as Paja Desk's New project takes them: split on commas,
/// blanks dropped.
pub fn split_preferences(line: &str) -> Vec<String> {
    line.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// The answers `paja project answer --answers <source>` reads: a file, or stdin for `-`.
fn read_answers(source: &str) -> Result<Value> {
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
