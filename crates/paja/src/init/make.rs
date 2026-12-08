//! `paja project make`: the project a finished interview planned, made as `paja init --new` makes
//! one for the plan's stacks, with the plan in `docs/plan.md`, the person's spec in
//! `docs/spec.md` and a "What this is" paragraph at the top of `CLAUDE.md`, all in its first
//! commit. With a note, the plan goes back to Mestari instead and nothing is made. The plan's
//! shape and Markdown are `mestari::interview`'s; the files and their places are this module's.

use anyhow::{bail, Result};
use serde::Serialize;

use super::generate::plan_stacks;
use super::scaffold::{make, NewReport, Planned};
use crate::home::Home;
use crate::mestari::interview::{self, Interview};

/// Where a planned project's plan goes.
const PLAN_FILE: &str = "docs/plan.md";
/// Where the person's spec goes, unchanged.
const SPEC_FILE: &str = "docs/spec.md";

/// What `paja project make` did: the interview as it stands, and the project when one was made.
#[derive(Debug, Clone, Serialize)]
pub struct Made {
    pub interview: Interview,
    /// What was made, as `paja init --new` reports it; none when the plan was only revised.
    pub project: Option<NewReport>,
}

impl Made {
    /// What `paja project make` prints without `--json`.
    pub fn text(&self) -> String {
        match &self.project {
            Some(project) => project.text(),
            None => self.interview.text(),
        }
    }
}

/// Make interview `name`'s planned project, then record `interview.made`; or, with `note`, have
/// Mestari revise the plan and make nothing.
pub fn make_project(home: &Home, name: &str, note: Option<&str>) -> Result<Made> {
    if let Some(note) = note {
        return Ok(Made {
            interview: interview::revise(home, name, note)?,
            project: None,
        });
    }
    let ready = interview::ready(home, name)?;
    let stacks = plan_stacks(&ready.stacks);
    if stacks.is_empty() {
        bail!(
            "the plan of {name} names no language or framework by name (it names {}); revise it \
             with `paja project make {name} --note \"<the language or framework to use>\"`",
            ready.stacks.join(", ")
        );
    }
    let brief = ready.brief();
    let mut files = vec![(PLAN_FILE, ready.plan.as_str())];
    if let Some(spec) = &ready.spec {
        files.push((SPEC_FILE, spec.as_str()));
    }
    let planned = Planned {
        summary: &ready.summary,
        brief: &brief,
        plan_file: PLAN_FILE,
        files,
    };
    let project = make(home, &ready.name, &ready.dir, &stacks, Some(&planned))?;
    let interview = interview::made(home, &ready)?;
    Ok(Made {
        interview,
        project: Some(project),
    })
}
