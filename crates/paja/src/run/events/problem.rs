//! An agent step reported a problem with its environment.

use serde::{Deserialize, Serialize};

/// An agent reported that something in its environment (a tool, a file, a permission, a check)
/// is broken or missing, or Mestari did for it (the hook refused several of its commands):
/// `{repo, number, round, role, reviewer, text}`, the item and round left out for an agent that
/// runs outside an item's run (triage, a spec draft, Huolto, `init`, the interview). A report
/// changes no verdict; it is shown to the person, never acted on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    /// The `.paja/models` role of the step that reported it.
    pub role: String,
    /// Which reviewer of the round, for a review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<u32>,
    pub text: String,
}
