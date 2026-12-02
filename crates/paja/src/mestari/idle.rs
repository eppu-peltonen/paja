//! What an idle `paja run --every` pass or pool does with the time: the daily triage of the
//! follow-up issues when it is due, else the weekly survey of the codebase when that is. When
//! both are due, triage goes first and the survey waits for the next idle pass.

use std::path::Path;

use serde_json::{json, Value};

use super::survey::{survey_if_due, Survey};
use super::triage::{triage_if_due, TriageReport};
use crate::home::Home;

/// What an idle pass did.
#[derive(Debug)]
pub enum IdleWork {
    Triage(TriageReport),
    Survey(Survey),
}

impl IdleWork {
    /// The line's `outcome`: `triage` or `survey`.
    pub fn outcome(&self) -> &'static str {
        match self {
            IdleWork::Triage(_) => TRIAGE,
            IdleWork::Survey(_) => SURVEY,
        }
    }

    /// The report alone, as its own command prints it.
    pub fn report(&self) -> Value {
        match self {
            IdleWork::Triage(report) => json!(report),
            IdleWork::Survey(survey) => json!(survey),
        }
    }

    /// The loop's line: `{"outcome": "triage", "triage": {...}}` or the same for `survey`.
    pub fn to_json(&self) -> Value {
        json!({ "outcome": self.outcome(), self.outcome(): self.report() })
    }
}

const TRIAGE: &str = "triage";
const SURVEY: &str = "survey";

/// An idle pass's work that failed, and which it was.
#[derive(Debug)]
pub struct IdleFailed {
    outcome: &'static str,
    pub error: anyhow::Error,
}

impl IdleFailed {
    /// The pool's line, tagged so it can't be read as a worker's: `{"outcome", "error"}`.
    pub fn to_json(&self) -> Value {
        json!({ "outcome": self.outcome, "error": format!("{:#}", self.error) })
    }
}

/// The daily triage of `repo` when it is due, else its weekly survey when that is; None when
/// neither is.
pub fn idle_work(home: &Home, repo: &Path) -> Result<Option<IdleWork>, IdleFailed> {
    let failed = |outcome| move |error| IdleFailed { outcome, error };
    if let Some(report) = triage_if_due(home, repo).map_err(failed(TRIAGE))? {
        return Ok(Some(IdleWork::Triage(report)));
    }
    let survey = survey_if_due(home, repo).map_err(failed(SURVEY))?;
    Ok(survey.map(IdleWork::Survey))
}
