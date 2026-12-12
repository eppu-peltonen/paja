//! [`Escalated`]: a run asked the person, and, for a change that touches the safety boundary,
//! the approved change it holds for them ([`Held`]).

use serde::{Deserialize, Serialize};

use super::{or_default, Approval};

/// A run asked the person: `{repo, number, rounds}`, with `boundary` when it asks because the
/// approved change touches the safety boundary (`.paja/boundary` on the default branch).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Escalated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub rounds: u32,
    /// None for any other escalation, and when it can't be read.
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub boundary: Option<Held>,
    /// The environment change the run opened for the item and holds for the person, because it
    /// touches the safety boundary. None for any other escalation, and when it can't be read.
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub environment: Option<EnvironmentHeld>,
}

impl Escalated {
    pub fn new(repo: &str, number: u64, rounds: u32) -> Self {
        Escalated {
            repo: Some(repo.to_string()),
            number,
            rounds,
            boundary: None,
            environment: None,
        }
    }
}

/// An environment change (`.paja/setup` and the CI toolchain version, nothing else) the run opened
/// as pull request `pr` from branch `branch` at `commit`, waiting for the person because it
/// touches the safety boundary `paths`. The person's approval merges it while `branch` is still at
/// `commit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentHeld {
    pub pr: String,
    pub branch: String,
    pub commit: String,
    pub paths: Vec<String>,
}

/// An approved change that waits for the person because it touches the safety boundary: `{paths,
/// pr, base, approval}`, with `merge_rounds` when there were any. The person's approval lands
/// `approval.commit` while the branch is still at it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    /// The boundary paths the change touches.
    pub paths: Vec<String>,
    /// The change's pull request, which the person reads before answering.
    pub pr: String,
    /// The default branch's tip the checks passed against.
    pub base: String,
    /// The reviewers' approval; its `commit` is the one the person is asked to approve.
    pub approval: Approval,
    /// How many rounds of the run had gone back for a conflict with the default branch, each of
    /// which raises its round limit: the approved change lands under the same limit.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub merge_rounds: u32,
}

/// Whether a count is left out of the payload.
fn is_zero(count: &u32) -> bool {
    *count == 0
}
