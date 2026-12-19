//! The facts of a run the event log records and several parts read: the `run.*` events, typed
//! in [`RunEvent`], the findings they carry, and what an agent step spent. Mestari writes them;
//! Jono, the usage report and Desk read them, so they live below all of those.

mod events;
mod finding;
mod verdict;
pub use events::{
    Approval, Arbitrated, Changed, Checked, Counts, EnvironmentHeld, Escalated, FollowUp, Held,
    Landed, Next, Prior, Problem, Pushed, Repeated, Reviewed, Round, RunEvent, Started, Step,
    StepDiscarded, StepOn, StepStarted, TamperChecked, Tampered, Turn,
};
pub use finding::{Finding, FindingKind};
pub use verdict::{ReviewVerdict, RoundVerdict, RulingVerdict};

use serde::{Deserialize, Serialize};

use crate::events::Event;

/// [`Started`].
pub const EV_STARTED: &str = "run.started";
/// [`Round`].
pub const EV_ROUND: &str = "run.round";
/// [`Step`].
pub const EV_STEP: &str = "run.step";
/// [`Reviewed`].
pub const EV_REVIEWED: &str = "run.reviewed";
/// [`StepStarted`].
pub const EV_STEP_STARTED: &str = "run.step_started";
/// [`Checked`].
pub const EV_CHECKED: &str = "run.checked";
/// [`StepDiscarded`].
pub const EV_STEP_DISCARDED: &str = "run.step_discarded";
/// [`Landed`].
pub const EV_LANDED: &str = "run.landed";
/// [`Pushed`]. A later landing of the item may push over that commit (see
/// `land::choose_lease`).
pub const EV_PUSHED: &str = "run.pushed";
/// [`Changed`].
pub const EV_CHANGED: &str = "run.changed";
/// [`Escalated`].
pub const EV_ESCALATED: &str = "run.escalated";
/// [`Arbitrated`].
pub const EV_ARBITRATED: &str = "run.arbitrated";
/// [`FollowUp`].
pub const EV_FOLLOW_UP: &str = "run.follow_up";
/// A run that waits for another to finish landing in the same repository: a [`Turn`]. Single
/// runs write it as pool workers do, so it is a `run.*` event.
pub const EV_MERGING: &str = "run.merging";
/// A run that takes its turn to land: a [`Turn`]. It holds the turn until the change lands, or
/// goes back to its builder.
pub const EV_LANDING: &str = "run.landing";
/// The name [`EV_MERGING`] had in logs written before the rename, read as it.
pub const OLD_MERGING: &str = "pool.merging";
/// The name [`EV_LANDING`] had in logs written before the rename, read as it.
pub const OLD_LANDING: &str = "pool.landing";
/// [`Problem`].
pub const EV_PROBLEM: &str = "run.problem";
/// [`Tampered`].
pub const EV_TAMPERED: &str = "run.tampered";
/// [`TamperChecked`].
pub const EV_TAMPER_CHECKED: &str = "run.tamper_checked";
/// An agent step's own final account, published in the run record unless `.paja/open` on the
/// default branch says `sessions = off`: `{repo, number, round, role, reviewer, text, cut}`,
/// (older logs hold `transcript: "not published"` with `sessions = full`). The role is `plan` (round 0: the
/// paths the planning agent chose and why), `build` or `fix` (the session's closing result, and
/// its question when it asked one), `review`, `re-review` or `review-2` (the whole review, with
/// `reviewer` as in `run.reviewed`) or `arbiter` (its reasoning, and its answer or question).
/// `text` went through [`crate::comment::redact_for_comment`] and was cut at
/// [`crate::comment::QUOTED_CHARS`] when `cut`.
pub const EV_ACCOUNT: &str = "run.account";
/// Whether an agent step's transcript was published to `paja-records`, recorded when the step
/// ends and only with `sessions = full`: `{repo, number, round, role, reviewer, published}`, plus
/// `path` and `commit` when it was, or `reason` when it was not.
pub const EV_TRANSCRIPT: &str = "run.transcript";

/// What one agent step spent, kept from the `claude -p` result. A field the result doesn't
/// have (an older Claude Code, a fake in tests) stays `None`: unknown, never zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StepUsage {
    /// `build` or `review`.
    pub step: String,
    /// Which reviewer of the round (1 or 2), for a review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<u32>,
    /// The role's line in `.paja/models` (`build`, `fix`, `review` and so on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The model `.paja/models` asked for, or None for the account's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What each model the session used spent, by model name (Claude Code's `modelUsage`).
    #[serde(default)]
    pub models: std::collections::BTreeMap<String, ModelUsage>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    /// Claude Code's estimate of the step's cost in US dollars.
    pub cost_usd: Option<f64>,
    pub num_turns: Option<u64>,
    /// The turn limit the step ran under (`--max-turns`); unknown in steps recorded before it
    /// was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u64>,
    pub duration_ms: Option<u64>,
    pub session_id: Option<String>,
    /// The step resumed an earlier session of the same run (a builder's fix round).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
    /// The `--fallback-model` the step was given, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    /// The fallback model served part of the step: it spent something in `models`, so the role
    /// didn't run only on the model `.paja/models` chose for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fell_back: bool,
    /// The usage window's status as the step's result reported it (`allowed`, `allowed_warning`,
    /// `rejected`), if it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_status: Option<String>,
    /// How much of the window was used, in percent, if the result said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_used_percent: Option<f64>,
    /// When the window resets, in milliseconds since the epoch, if the result said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_resets_at: Option<u64>,
    /// Each window the result named (`five_hour`, `seven_day` and so on), with its own share
    /// and reset time. Empty for a result that named none, and in steps recorded before it was
    /// kept.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub windows: std::collections::BTreeMap<String, WindowUse>,
    /// The program (or tool) of each command the deny-list hook refused in the session, one
    /// entry per refusal, so its length is how many were refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
    /// How many times the stop hook sent the session back because a quick check (`.paja/quick`)
    /// or the structure check failed when it wanted to stop.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sent_back: u32,
    /// What went wrong in the stop hook (a quick check out of time, a hook that couldn't run),
    /// each reported as a `run.problem`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_problems: Vec<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One usage window's state as a step recorded it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowUse {
    /// The share used, in percent.
    pub used_percent: f64,
    /// When it resets, in milliseconds since the epoch.
    pub resets_at: u64,
}

/// One model's share of a step, from Claude Code's `modelUsage`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

impl StepUsage {
    /// Whether the step's result reported the usage window at all.
    pub fn reports_window(&self) -> bool {
        self.window_status.is_some()
            || self.window_used_percent.is_some()
            || self.window_resets_at.is_some()
    }

    /// The agent steps the log's `run.round` events recorded, oldest first.
    pub fn recorded(events: &[Event]) -> impl Iterator<Item = StepUsage> + '_ {
        events
            .iter()
            .filter(|e| e.kind == EV_ROUND)
            .filter_map(|e| e.data["steps"].as_array())
            .flatten()
            .filter_map(|s| serde_json::from_value::<StepUsage>(s.clone()).ok())
    }
}
