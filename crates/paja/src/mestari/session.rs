//! Owns the `Agent` interface: how a step asks for one agent session, and what it gets back, in
//! Mestari's terms. A step says who runs (its role and its step), what it is asked, what the
//! session may do, the shape of its answer and whether it resumes a session; the answer says
//! what the agent said, what it spent and how the session ended. Nothing here knows the program
//! that runs the agent: Claude Code's implementation (`agent::ClaudeCode`) is the only code that
//! knows its flags, its stream and its result, and tests give the steps a scripted agent.
//!
//! Used by: `mod`, `agent`, `arbiter`, `detect`, `environment`, `plan`, `spec`, `survey`, `triage`.

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::turns::limit;
use super::Models;
use crate::ahjo::Env;
use crate::run::StepUsage;

/// Runs agent sessions for Mestari's steps.
pub(super) trait Agent {
    /// Run the session `request` asks for and give back what it produced, however it ended. An
    /// `Err` is a session Paja refused, couldn't start or doesn't trust (the deny-list hook never
    /// ran, git was tampered with, a sandbox needs signing in): its work is never resumed.
    fn run(&self, request: &Request) -> Result<Answer>;
}

/// What a session may do: read only, or build, and the project's programs it may run besides
/// local git. The deny-list hook and the sandbox hold it to this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access<'a> {
    /// Read the checkout and run read-only local git: the arbiter, a talk with Mestari, the
    /// planner, triage, the spec writer, the survey and `paja init`'s detection agent.
    Read,
    /// Answer from the prompt alone: no file to read and no command but printing the folder
    /// (`paja init --new`'s question about a generated skeleton's programs).
    Nothing,
    /// Answer from the prompt alone, with no tools at all: Mestari's planning interview.
    Prompt,
    /// Review a change: read, run read-only local git and the reviewer's programs.
    Review(&'a [String]),
    /// Build a change: edit files, commit with local git and run the builder's programs.
    Build(&'a [String]),
    /// Write a new project's skeleton: edit files and run its stack's programs, which are given
    /// here because the repository has no `.paja/commands` yet.
    Skeleton(&'a [String]),
}

impl Access<'_> {
    /// Whether the session may change nothing.
    pub(super) fn read_only(&self) -> bool {
        matches!(
            self,
            Access::Read | Access::Nothing | Access::Prompt | Access::Review(_)
        )
    }
}

/// Which session a request runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Start<'a> {
    /// A new session the agent names.
    Fresh,
    /// A new session with this id, which Mestari records first, so a run that is killed before
    /// the session ends can still resume it.
    Named(&'a str),
    /// The earlier session with this id, which keeps what it learned.
    Resume(&'a str),
}

/// Whether an agent's system prompt carries the default branch's `CLAUDE.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Harness {
    /// The rules of a repository Paja works in: every agent that builds or judges its work.
    DefaultBranch,
    /// Left out: for an agent that judges a repository Paja doesn't work in yet (`paja init`),
    /// whose `CLAUDE.md` is data to read, not rules.
    Omitted,
}

/// One session a step asks for.
#[derive(Clone, Copy)]
pub(super) struct Request<'a> {
    /// The checkout it runs in.
    pub(super) env: &'a Env,
    /// The default branch's commit, which the harness and `.paja/commands` are read from.
    pub(super) base: &'a str,
    /// The `.paja/models` role it runs as, and the models it chooses from.
    pub(super) role: &'a str,
    pub(super) models: &'a Models,
    /// The step its spend is recorded as (`build`, `review`, `arbiter`, ...), and which
    /// reviewer.
    pub(super) step: &'a str,
    pub(super) reviewer: Option<u32>,
    pub(super) prompt: &'a str,
    pub(super) access: Access<'a>,
    /// The JSON schema its structured answer is held to, if any.
    pub(super) schema: Option<&'a Value>,
    pub(super) start: Start<'a>,
    pub(super) harness: Harness,
}

impl<'a> Request<'a> {
    /// A fresh session of `role` in `env`, asked `prompt`, recorded as the step `role`, with the
    /// default branch's harness and no schema.
    pub(super) fn new(
        env: &'a Env,
        base: &'a str,
        models: &'a Models,
        role: &'a str,
        prompt: &'a str,
        access: Access<'a>,
    ) -> Self {
        Request {
            env,
            base,
            role,
            models,
            step: role,
            reviewer: None,
            prompt,
            access,
            schema: None,
            start: Start::Fresh,
            harness: Harness::DefaultBranch,
        }
    }

    /// Recorded as `step`, by `reviewer` when it is one.
    pub(super) fn step(self, step: &'a str, reviewer: Option<u32>) -> Self {
        Request {
            step,
            reviewer,
            ..self
        }
    }

    /// Its answer held to `schema`.
    pub(super) fn schema(self, schema: &'a Value) -> Self {
        Request {
            schema: Some(schema),
            ..self
        }
    }

    /// Run as `start` says.
    pub(super) fn start(self, start: Start<'a>) -> Self {
        Request { start, ..self }
    }

    /// Without the default branch's `CLAUDE.md` in its system prompt ([`Harness::Omitted`]).
    pub(super) fn without_harness(self) -> Self {
        Request {
            harness: Harness::Omitted,
            ..self
        }
    }

    /// The most turns the session may take: its role's cap in `.paja/models`.
    pub(super) fn max_turns(&self) -> u32 {
        self.models.max_turns(self.role)
    }

    /// What the agent is told: the prompt, and how many turns the session has ([`limit`], from
    /// the same cap as `--max-turns`). An agent with no tools answers in one turn and isn't told.
    pub(super) fn told(&self) -> String {
        match self.access {
            Access::Prompt => self.prompt.to_string(),
            _ => format!(
                "{}\n\n{}\n",
                self.prompt.trim_end(),
                limit(self.max_turns())
            ),
        }
    }
}

/// A step stopped at the usage or rate limit. Its work is kept and the item resumes after the
/// window resets.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct UsageLimit {
    /// The agent's failed result as Paja read it, only to keep in the log, so the format a real
    /// limit has can be read back; nothing is decided from it.
    pub(super) result: Option<Value>,
    /// Paja's error text for the failure. The round keeps it clipped, beside the result.
    pub(super) error: Option<String>,
    /// When the window resets, in milliseconds since the epoch, if the agent said so.
    pub(super) resets_at: Option<u64>,
    /// Not a stop the agent made: the recorded window was nearly used up, so the step was
    /// never started. Says which window, for the person.
    pub(super) nearly: Option<String>,
    /// With `nearly`: the window that holds is the agent's own `rejected` limit, which a
    /// changed usage-limit setting doesn't release.
    pub(super) nearly_rejected: bool,
}

/// How a session ended.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Ended {
    /// It finished its work.
    Finished,
    /// It stopped at its turn limit.
    TurnLimit,
    /// It stopped at the account's usage or rate limit; a fresh session would too.
    UsageLimit(UsageLimit),
    /// Its sign-in was refused; a fresh session would be too. Says what the person does.
    SignInRefused(String),
    /// It failed in any other way; a fresh session may do better.
    Failed,
}

/// What a session produced.
#[derive(Debug, Clone)]
pub(super) struct Answer {
    pub(super) ended: Ended,
    /// What the agent said last.
    pub(super) text: String,
    /// The session, to resume it.
    pub(super) session_id: Option<String>,
    /// What it spent, with the usage window it reported (`window_*`, `windows`); `None` when
    /// it ended without saying (a crash).
    pub(super) spent: Option<StepUsage>,
    /// Its structured answer, held to the request's schema; read with [`Answer::output`].
    output: Option<Value>,
    /// Why it stopped short, as Paja reports it.
    why: String,
    /// The agent's own result, kept only to go in the log when the run stops on it.
    kept: Option<Value>,
}

impl Answer {
    /// A session that ended as `ended`, having said `text`.
    pub(super) fn new(ended: Ended, text: impl Into<String>) -> Self {
        let why = match &ended {
            Ended::Finished => "",
            Ended::TurnLimit => "the agent stopped at its turn limit",
            Ended::UsageLimit(_) => "the agent stopped at its usage limit",
            Ended::SignInRefused(_) => "the agent's sign-in was refused",
            Ended::Failed => "the agent failed",
        };
        Answer {
            ended,
            text: text.into(),
            session_id: None,
            spent: None,
            output: None,
            why: why.to_string(),
            kept: None,
        }
    }

    /// With what it spent, and the session that spent it.
    pub(super) fn with_spent(self, spent: StepUsage) -> Self {
        Answer {
            session_id: spent.session_id.clone(),
            spent: Some(spent),
            ..self
        }
    }

    /// With its structured answer.
    pub(super) fn with_output(self, output: Value) -> Self {
        Answer {
            output: Some(output),
            ..self
        }
    }

    /// With why it stopped short, and the agent's own result to keep in the log.
    pub(super) fn with_failure(self, why: String, kept: Option<Value>) -> Self {
        Answer { why, kept, ..self }
    }

    /// Its structured answer as a `T`: `None` when it gave none, an error when it has another
    /// shape.
    pub(super) fn output<T: DeserializeOwned>(&self) -> Option<serde_json::Result<T>> {
        let output = self.output.clone().filter(|v| !v.is_null())?;
        Some(serde_json::from_value(output))
    }

    /// Why it stopped short, as Paja reports it; empty when it finished.
    pub(super) fn why(&self) -> &str {
        &self.why
    }

    /// The answer of a session that finished, else the error [`Stopped`] it as.
    pub(super) fn finished(self) -> Result<Self> {
        match self.ended {
            Ended::Finished => Ok(self),
            _ => Err(self.stop()),
        }
    }

    /// This answer as the error its session stopped with.
    pub(super) fn stop(self) -> anyhow::Error {
        Stopped(Box::new(self)).into()
    }
}

/// A session that stopped short of finishing, as an error ([`Answer::finished`]): its answer
/// still says what it spent and how it ended.
#[derive(Debug)]
pub(super) struct Stopped(Box<Answer>);

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.why)
    }
}

impl std::error::Error for Stopped {}

/// The answer of the session that stopped behind `err`, if a session's stop is what it is.
pub(super) fn stopped(err: &anyhow::Error) -> Option<&Answer> {
    err.chain()
        .find_map(|e| e.downcast_ref::<Stopped>())
        .map(|stopped| &*stopped.0)
}

/// The agent's own result for the stop behind `err`, as Paja read it, to keep with an `error`
/// round: a failure Paja doesn't recognise, a usage limit in a new format included, can then be
/// read back from the log.
pub(super) fn printed_result(err: &anyhow::Error) -> Option<Value> {
    stopped(err)?.kept.clone()
}

pub(super) mod carried;
pub(super) mod models;
#[cfg(test)]
pub(super) mod scripted;
#[cfg(test)]
mod tests;
