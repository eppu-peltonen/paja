//! The `run.*` events Mestari records: one type per kind, each exactly the payload it is written
//! as, and [`RunEvent`] over them, whose [`RunEvent::read`] and [`RunEvent::write`] are the only
//! code that turns one into JSON or back.
//!
//! Logs older releases wrote stay readable: a field a release didn't write yet is an `Option`
//! or has a default, a field a type doesn't know is ignored, and a part of a payload its readers
//! never needed whole (a step, a prior, an approval) reads as absent when it can't be read,
//! rather than losing the event. No `repo` on events from before items carried one: Jono's
//! replay places those. The legacy `pool.merging` and `pool.landing` kinds read as
//! [`RunEvent::Merging`] and [`RunEvent::Landing`], here and nowhere else.

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{
    Finding, ReviewVerdict, RoundVerdict, RulingVerdict, StepUsage, EV_ARBITRATED, EV_CHANGED,
    EV_CHECKED, EV_ESCALATED, EV_FOLLOW_UP, EV_LANDED, EV_LANDING, EV_MERGING, EV_PROBLEM,
    EV_PUSHED, EV_REVIEWED, EV_ROUND, EV_STARTED, EV_STEP, EV_STEP_DISCARDED, EV_STEP_STARTED,
    EV_TAMPERED, EV_TAMPER_CHECKED, OLD_LANDING, OLD_MERGING,
};
use crate::events::Event;
use crate::home::{Home, HomeLock};

mod escalated;
pub use escalated::{EnvironmentHeld, Escalated, Held};
mod problem;
pub use problem::Problem;

/// A run of an item started: `{repo, number, env, base, backend, backend_why}`, with
/// `unattended` when nobody confirmed it. `backend` is the sandbox it runs in, `backend_why` why,
/// and `agent_sandbox` (when true) says Claude Code's sandbox confines the agents' own commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    /// The environment the run works in.
    pub env: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_why: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_sandbox: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unattended: bool,
}

/// A builder session is about to start: `{repo, number, round, role, session_id, branch,
/// resumed}`, its session id recorded before it runs, so a run that is killed mid-session can
/// resume it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepStarted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub session_id: String,
    /// The branch the session works on: a session is resumed only on the same branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub resumed: bool,
}

/// A step of a round starts: `{repo, number, round, role}`, with what [`StepOn`] says. The role
/// is a `.paja/models` role for an agent step, `checks` for Vasara's checks, or `ci` (waiting for
/// CI) or `land` (no CI) once the pull request is open. What a finished step spent is in
/// [`Round`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    pub role: String,
    #[serde(flatten)]
    pub on: StepOn,
}

/// What a step runs on: an agent session or Vasara's checks, or a pull request once it is open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StepOn {
    /// `{pr}`: waiting for CI on the pull request, or landing it.
    PullRequest { pr: String },
    /// `{model, reviewer, reviewers}`, each `null` when it doesn't apply: the model
    /// `.paja/models` gives the role, which reviewer of the round (from 1) and how many the round
    /// has, for a review. Vasara's checks add `outside_cone`, at most a few of the paths the
    /// change touches outside the sparse checkout's cone, and `outside_cone_more`, how many more.
    Session {
        model: Option<String>,
        reviewer: Option<u32>,
        reviewers: Option<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        outside_cone: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outside_cone_more: Option<usize>,
    },
}

/// A builder session's work was thrown away (the hook never ran), so it is never resumed:
/// `{repo, number, session_id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepDiscarded {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    pub session_id: String,
}

/// How many structure findings a passing or failing judgement has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// Findings that fail the check.
    pub over: usize,
    /// Findings already so on the base that didn't get worse, which pass.
    pub inherited: usize,
}

/// Vasara's checks passed on a commit: `{repo, number, round, commit, base, checks_passed,
/// structure, landing, repeated}` (`structure` and `landing` on newer events only, `repeated`
/// only when a check passed when run again). `landing`: the commit
/// is Paja's own merge of the default branch into an approved change, checked again before it
/// lands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// How many check commands ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_passed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<Counts>,
    #[serde(default)]
    pub landing: bool,
    /// A check command that passed only when run again; none on older events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated: Option<Repeated>,
}

/// A check command that failed, left the worktree as it was and passed when run once more on
/// the same commit: `{command, first}`, `first` the end of its first run's output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repeated {
    pub command: String,
    pub first: String,
}

/// The files a round's change touches against the default branch, once its checks passed:
/// `{repo, number, round, paths}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    #[serde(default)]
    pub paths: Vec<String>,
}

/// A reviewer's [`ReviewVerdict`] is in: `{repo, number, round, reviewer, verdict}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reviewed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    /// Which reviewer of the round, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<u32>,
    pub verdict: ReviewVerdict,
}

/// What an earlier round's reviewers asked for, so the next review judges only the fix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prior {
    /// The commit those reviewers judged.
    pub reviewed: String,
    /// The fix plan they handed the builder, one numbered step per finding in the change (or,
    /// in a log written before plans, the blockers they named); after a red CI, its failure.
    pub blockers: String,
    /// Their findings outside the change, for the next reviewer to keep or drop. Findings in
    /// the change are among the fixes asked for (`blockers`), which the next review checks.
    pub follow_ups: Vec<Finding>,
}

/// A round's review that every reviewer approved, as [`Round`] records it in `approved`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    /// The commit the review read.
    pub reviewed: String,
    /// The commit the change lands as: the one reviewed, or Paja's own merge of the default
    /// branch into it at the turn to land, checked again.
    pub commit: String,
    /// How many reviewers approved it: a change that needs more now is reviewed again.
    pub reviewers: usize,
    /// The findings it lands with, in the change and outside it.
    pub findings: Vec<Finding>,
}

/// What the round after a round starts from, so a run that stops can be resumed there:
/// `{feedback, prior, noted}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Next {
    /// What the builder is asked to address.
    #[serde(default)]
    pub feedback: String,
    /// What the reviewers asked for, which the next review narrows itself to; `null` for none.
    #[serde(default, deserialize_with = "or_default")]
    pub prior: Option<Prior>,
    /// With no `prior`, the findings outside the change the latest review noted, kept for the
    /// next review to keep or drop (a prior's `follow_ups` hold them otherwise). Left out when
    /// there are none.
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub noted: Vec<Finding>,
}

/// A round ended: `{repo, number, round, verdict, detail, steps}`, `steps` what each agent step
/// of it spent. A round after which the loop goes on has `next`; one a review ended has `noted`
/// (the findings outside the change, an empty list for none) and, when every reviewer approved,
/// `approved`. A round that stopped at the usage limit has `resets_at`, `claude_result` and
/// `claude_error` (each `null` when unknown) and, for a hold Paja made itself before any step,
/// `window_hold`, `window_why` and `window_rejected`. A round that stopped on an error may keep
/// Claude Code's result in `claude_result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Round {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    /// Any word reads (an unknown one as [`RoundVerdict::Other`]); a payload with no verdict, or
    /// a verdict that isn't a string, reads as None, so the round's steps still count.
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub verdict: Option<RoundVerdict>,
    #[serde(default)]
    pub detail: String,
    /// The steps that can be read; one that can't is left out.
    #[serde(default, deserialize_with = "each")]
    pub steps: Vec<StepUsage>,
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub next: Option<Next>,
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub noted: Option<Vec<Finding>>,
    #[serde(
        default,
        deserialize_with = "or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub approved: Option<Approval>,
    /// When the usage window resets, in milliseconds since the epoch: `Some(None)` for a stop
    /// that gave no time, `None` for a round that didn't stop at the limit.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub resets_at: Option<Option<u64>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_hold: bool,
    /// Which window held the work back, for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_why: Option<String>,
    /// The window that held is the agent's own `rejected` limit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_rejected: bool,
    /// Claude Code's failed result as Paja read it: Claude Code's shape, not Paja's, kept only
    /// to be read back. `Some(Value::Null)` is written as `null`.
    #[serde(
        default,
        deserialize_with = "kept",
        skip_serializing_if = "Option::is_none"
    )]
    pub claude_result: Option<Value>,
    /// Paja's error text for the stop, clipped.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub claude_error: Option<Option<String>>,
}

impl Round {
    /// A round with the fields every round records, and none of the others.
    pub fn new(
        repo: &str,
        number: u64,
        round: u32,
        verdict: RoundVerdict,
        detail: String,
        steps: Vec<StepUsage>,
    ) -> Self {
        Round {
            repo: Some(repo.to_string()),
            number,
            round,
            verdict: Some(verdict),
            detail,
            steps,
            next: None,
            noted: None,
            approved: None,
            resets_at: None,
            window_hold: false,
            window_why: None,
            window_rejected: false,
            claude_result: None,
            claude_error: None,
        }
    }
}

/// A run waits for its turn to land (`run.merging`) or takes it (`run.landing`): `{repo,
/// number, round}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
}

/// Mestari pushed an item's branch to land it: `{repo, number, commit}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pushed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    pub commit: String,
}

/// An item's change landed: `{repo, number, pr, rounds, merge_commit, checks_passed}`, the last
/// two `null` when unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Landed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub pr: Option<String>,
    #[serde(default)]
    pub rounds: u32,
    #[serde(default)]
    pub merge_commit: Option<String>,
    #[serde(default)]
    pub checks_passed: Option<u64>,
}

/// The arbiter agent looked at an escalation before it reached the person: `{repo, number,
/// round, verdict, model, steps}`, its [`RulingVerdict`], with the `answer` and its `reason`, or
/// the `question`, and `overruled` (`null` when not) when the arbiter wanted to answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arbitrated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub round: u32,
    pub verdict: RulingVerdict,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "each")]
    pub steps: Vec<StepUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// Why Mestari overruled the arbiter's answer: `Some(None)` when it wanted to ask and
    /// nothing was overruled.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub overruled: Option<Option<String>>,
}

impl Arbitrated {
    /// A ruling of the arbiter that escalates, with nothing said yet: set the `question`, or the
    /// `answer` and `reason`, and `overruled`, as the ruling was.
    pub fn new(
        repo: &str,
        number: u64,
        round: u32,
        model: Option<String>,
        used: StepUsage,
    ) -> Self {
        Arbitrated {
            repo: Some(repo.to_string()),
            number,
            round,
            verdict: RulingVerdict::Escalate,
            model,
            steps: vec![used],
            answer: None,
            reason: None,
            question: None,
            overruled: None,
        }
    }
}

/// A review finding the change landed without: `{repo, number, finding, issue, error}`. No
/// issue is filed for it (`error` says `not filed: ...`); older logs hold ones that were.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowUp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub finding: String,
    #[serde(default)]
    pub issue: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Branch code changed git's configuration in a repository; Paja runs no git or gh there until
/// a person has checked it: `{repo, work_repo, number, error}`. `repo` is the git directory the
/// tamper lock keys on, `work_repo` the item's repository, so the queue can still be read there
/// without gh.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tampered {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    #[serde(default)]
    pub error: String,
}

/// A person checked a repository after a tamper stop: `{repo}`, the key [`Tampered`] names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TamperChecked {
    pub repo: String,
}

/// A `run.*` event, typed.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Started(Started),
    StepStarted(StepStarted),
    Step(Step),
    StepDiscarded(StepDiscarded),
    Checked(Checked),
    Changed(Changed),
    Reviewed(Reviewed),
    Round(Box<Round>),
    Merging(Turn),
    Landing(Turn),
    Pushed(Pushed),
    Landed(Landed),
    Escalated(Escalated),
    Arbitrated(Arbitrated),
    FollowUp(FollowUp),
    Tampered(Tampered),
    TamperChecked(TamperChecked),
    Problem(Problem),
}

impl RunEvent {
    /// `event` as a run event: None for a kind that isn't one of these, and for a payload that
    /// can't be read as its kind's, which a replay skips.
    pub fn read(event: &Event) -> Option<RunEvent> {
        let data = &event.data;
        let read = match event.kind.as_str() {
            EV_STARTED => Deserialize::deserialize(data).map(RunEvent::Started),
            EV_STEP_STARTED => Deserialize::deserialize(data).map(RunEvent::StepStarted),
            EV_STEP => Deserialize::deserialize(data).map(RunEvent::Step),
            EV_STEP_DISCARDED => Deserialize::deserialize(data).map(RunEvent::StepDiscarded),
            EV_CHECKED => Deserialize::deserialize(data).map(RunEvent::Checked),
            EV_CHANGED => Deserialize::deserialize(data).map(RunEvent::Changed),
            EV_REVIEWED => Deserialize::deserialize(data).map(RunEvent::Reviewed),
            EV_ROUND => Deserialize::deserialize(data).map(RunEvent::Round),
            EV_MERGING | OLD_MERGING => Deserialize::deserialize(data).map(RunEvent::Merging),
            EV_LANDING | OLD_LANDING => Deserialize::deserialize(data).map(RunEvent::Landing),
            EV_PUSHED => Deserialize::deserialize(data).map(RunEvent::Pushed),
            EV_LANDED => Deserialize::deserialize(data).map(RunEvent::Landed),
            EV_ESCALATED => Deserialize::deserialize(data).map(RunEvent::Escalated),
            EV_ARBITRATED => Deserialize::deserialize(data).map(RunEvent::Arbitrated),
            EV_FOLLOW_UP => Deserialize::deserialize(data).map(RunEvent::FollowUp),
            EV_TAMPERED => Deserialize::deserialize(data).map(RunEvent::Tampered),
            EV_TAMPER_CHECKED => Deserialize::deserialize(data).map(RunEvent::TamperChecked),
            EV_PROBLEM => Deserialize::deserialize(data).map(RunEvent::Problem),
            _ => return None,
        };
        read.ok()
    }

    /// The event's kind and payload, to record.
    pub fn write(&self) -> Result<(&'static str, Value)> {
        let (kind, data) = match self {
            RunEvent::Started(e) => (EV_STARTED, serde_json::to_value(e)),
            RunEvent::StepStarted(e) => (EV_STEP_STARTED, serde_json::to_value(e)),
            RunEvent::Step(e) => (EV_STEP, serde_json::to_value(e)),
            RunEvent::StepDiscarded(e) => (EV_STEP_DISCARDED, serde_json::to_value(e)),
            RunEvent::Checked(e) => (EV_CHECKED, serde_json::to_value(e)),
            RunEvent::Changed(e) => (EV_CHANGED, serde_json::to_value(e)),
            RunEvent::Reviewed(e) => (EV_REVIEWED, serde_json::to_value(e)),
            RunEvent::Round(e) => (EV_ROUND, serde_json::to_value(e)),
            RunEvent::Merging(e) => (EV_MERGING, serde_json::to_value(e)),
            RunEvent::Landing(e) => (EV_LANDING, serde_json::to_value(e)),
            RunEvent::Pushed(e) => (EV_PUSHED, serde_json::to_value(e)),
            RunEvent::Landed(e) => (EV_LANDED, serde_json::to_value(e)),
            RunEvent::Escalated(e) => (EV_ESCALATED, serde_json::to_value(e)),
            RunEvent::Arbitrated(e) => (EV_ARBITRATED, serde_json::to_value(e)),
            RunEvent::FollowUp(e) => (EV_FOLLOW_UP, serde_json::to_value(e)),
            RunEvent::Tampered(e) => (EV_TAMPERED, serde_json::to_value(e)),
            RunEvent::TamperChecked(e) => (EV_TAMPER_CHECKED, serde_json::to_value(e)),
            RunEvent::Problem(e) => (EV_PROBLEM, serde_json::to_value(e)),
        };
        Ok((kind, data?))
    }

    /// Append the event to the home's log, taking the home lock.
    pub fn record(&self, home: &Home) -> Result<Event> {
        self.append(home, &home.lock()?)
    }

    /// Append the event to the home's log under `lock`, the home lock the caller holds.
    pub fn append(&self, home: &Home, lock: &HomeLock) -> Result<Event> {
        let (kind, data) = self.write()?;
        home.events().append(lock, kind, data)
    }
}

/// A part of a payload its readers take as absent (the default) when it can't be read.
fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).unwrap_or_default())
}

/// A list whose items are read one by one, leaving out any that can't be read.
fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
) -> Result<Vec<T>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}

/// A field that is there, `null` too, read as `Some`.
fn kept<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// A field that is there, maybe `null`: `Some(None)` for `null`, and `None` (the default) only
/// when it is missing.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests;
