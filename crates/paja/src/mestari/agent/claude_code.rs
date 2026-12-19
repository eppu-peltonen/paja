//! Claude Code behind Mestari's [`Agent`] interface: a step's [`Request`] becomes one headless
//! `claude -p` session ([`super::claude_with`]: the flags, the hook settings and self-test, the
//! sandbox, `GitGuard`, the stream), and its result becomes an [`Answer`], with how the session
//! ended read from each format Claude Code has used. The only code that knows Claude Code's
//! flags, tool names and result fields, with its parent `agent`.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use super::{
    claude_with, not_retried, usage_check_result, usage_limit, ClaudeFailed, Session, TurnLimit,
};
use crate::home::Home;
use crate::mestari::clip;
use crate::mestari::session::{Access, Agent, Answer, Ended, Request, Start, UsageLimit};
use crate::mestari::Models;
use crate::run::StepUsage;

/// Headless Claude Code, run for the factory whose home this is.
pub(in crate::mestari) struct ClaudeCode<'h> {
    home: &'h Home,
}

impl<'h> ClaudeCode<'h> {
    pub(in crate::mestari) fn new(home: &'h Home) -> Self {
        ClaudeCode { home }
    }
}

impl Agent for ClaudeCode<'_> {
    fn run(&self, request: &Request) -> Result<Answer> {
        let tools = allowed_tools(request.access);
        let tools: Vec<&str> = tools.iter().map(String::as_str).collect();
        let mut args = Vec::new();
        if let Start::Named(id) = request.start {
            args.extend(["--session-id".to_string(), id.to_string()]);
        }
        args.extend(model_args(request.models, request.role));
        if let Start::Resume(id) = request.start {
            args.extend(["--resume".to_string(), id.to_string()]);
        }
        // A repository with no `.paja/commands` yet gives its skeleton agent's programs here.
        let programs = match request.access {
            Access::Skeleton(programs) => Some(programs),
            _ => None,
        };
        let told = request.told();
        let session = Session {
            prompt: &told,
            defined: defined_tools(request.access),
            tools: &tools,
            schema: request.schema,
            read_only: request.access.read_only(),
            model_args: &args,
            max_turns: request.max_turns(),
            quick: checks_on_stop(request.role),
        };
        let (env, base) = (request.env, request.base);
        let ran = claude_with(self.home, env, base, &session, programs, request.harness);
        answer_of(request, ran)
    }
}

/// Whether a session on `role` runs the quick checks when it stops: a builder's, `build` and
/// `fix`, and no other.
fn checks_on_stop(role: &str) -> bool {
    matches!(role, "build" | "fix")
}

/// The flags `claude -p` gets for a role: its turn limit, and its model, effort and fallback
/// model when `.paja/models` (or the person's settings) name the role.
pub(in crate::mestari) fn model_args(models: &Models, role: &str) -> Vec<String> {
    let mut args = vec![
        "--max-turns".to_string(),
        models.max_turns(role).to_string(),
    ];
    let Some(chosen) = models.chosen(role) else {
        return args;
    };
    args.extend(["--model".to_string(), chosen.model.clone()]);
    if let Some(effort) = &chosen.effort {
        args.extend(["--effort".to_string(), effort.clone()]);
    }
    if let Some(fallback) = models.fallback_for(role) {
        args.extend(["--fallback-model".to_string(), fallback.to_string()]);
    }
    args
}

/// The `--allowedTools` entries for the project's programs.
pub(in crate::mestari) fn program_tools(programs: &[String]) -> Vec<String> {
    programs.iter().map(|p| format!("Bash({p} *)")).collect()
}

/// The built-in tools a session has at all, for what it may do: reviewers read and run commands,
/// builders also edit, and an agent that answers from its prompt alone has none.
/// `--allowedTools` and the deny-list hook still decide what each call may do.
fn defined_tools(access: Access) -> &'static str {
    match access {
        Access::Prompt => "",
        access if access.read_only() => "Read,Glob,Grep,Bash",
        _ => "Read,Edit,Write,Glob,Grep,Bash",
    }
}

/// What a session may use without asking, for what it may do. The deny-list hook still decides
/// each call.
fn allowed_tools(access: Access) -> Vec<String> {
    const EDIT: [&str; 5] = ["Read", "Edit", "Write", "Glob", "Grep"];
    let (lead, programs, rest): (&[&str], &[String], &[&str]) = match access {
        Access::Prompt => (&[], &[], &[]),
        Access::Read => (&READ_ONLY_TOOLS, &[], &[]),
        // Nothing is pre-approved but a command that prints the folder.
        Access::Nothing => (&["Bash(pwd)"], &[], &[]),
        Access::Review(programs) => (
            &["Read", "Glob", "Grep"],
            programs,
            &[
                "Bash(git status*)",
                "Bash(git diff*)",
                "Bash(git log*)",
                "Bash(tail *)",
                "Bash(head *)",
                "Bash(grep *)",
                "Bash(wc *)",
                "Bash(pwd)",
                "Bash(git show*)",
            ],
        ),
        Access::Build(programs) => (
            &EDIT,
            programs,
            &[
                "Bash(git add *)",
                "Bash(git commit *)",
                "Bash(git rm *)",
                "Bash(git status*)",
                "Bash(git diff*)",
                "Bash(git show*)",
                "Bash(git log*)",
                "Bash(tail *)",
                "Bash(head *)",
                "Bash(grep *)",
                "Bash(wc *)",
                "Bash(pwd)",
            ],
        ),
        Access::Skeleton(programs) => (&EDIT, programs, &READ_ONLY_TOOLS[3..]),
    };
    let named = |tools: &[&str]| tools.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    [named(lead), program_tools(programs), named(rest)].concat()
}

/// The tools of a session that only reads: reading, and read-only local git.
const READ_ONLY_TOOLS: [&str; 12] = [
    "Read",
    "Glob",
    "Grep",
    "Bash(git status*)",
    "Bash(git diff*)",
    "Bash(git log*)",
    "Bash(git show*)",
    "Bash(tail *)",
    "Bash(head *)",
    "Bash(grep *)",
    "Bash(wc *)",
    "Bash(pwd)",
];

/// The answer of a session `claude_with` ran, from its result: finished; at its turn limit; at
/// the usage limit, with its reset time; refused sign-in; or failed. An error that is no session
/// Claude Code ran (Paja refused or distrusted it, or it never started) stays an error.
fn answer_of(request: &Request, ran: Result<Value>) -> Result<Answer> {
    let err = match ran {
        Ok(result) => return Ok(answer(request, Ended::Finished, Some(&result))),
        Err(err) => err,
    };
    if let Some(TurnLimit(result)) = err.chain().find_map(|e| e.downcast_ref::<TurnLimit>()) {
        let stopped = answer(request, Ended::TurnLimit, Some(result));
        return Ok(stopped.with_failure(err.to_string(), Some(kept_result(result))));
    }
    let Some(ClaudeFailed(text, result)) =
        err.chain().find_map(|e| e.downcast_ref::<ClaudeFailed>())
    else {
        return Err(err);
    };
    let ended = match (usage_limit(&err), result.as_ref().and_then(not_retried)) {
        (Some(limit), _) => Ended::UsageLimit(UsageLimit {
            result: limit.result.as_ref().map(kept_result),
            ..limit
        }),
        (None, Some(fix)) => Ended::SignInRefused(fix.to_string()),
        (None, None) => Ended::Failed,
    };
    let failed = answer(request, ended, result.as_ref());
    Ok(failed.with_failure(text.clone(), result.as_ref().map(kept_result)))
}

/// An answer that ended as `ended`, read from Claude Code's `result` when it printed one.
fn answer(request: &Request, ended: Ended, result: Option<&Value>) -> Answer {
    let Some(result) = result else {
        return Answer::new(ended, "");
    };
    let (step, reviewer) = (request.step, request.reviewer);
    let spent = StepUsage::from_result(step, reviewer, request.models, request.role, result);
    let text = result["result"].as_str().unwrap_or_default();
    let said = Answer::new(ended, text).with_spent(spent);
    match result.get("structured_output") {
        Some(output) => said.with_output(output.clone()),
        None => said,
    }
}

/// What a usage check read: its step, with the window Claude Code reported, and whether Claude
/// Code refused the check at its usage limit.
pub(in crate::mestari) struct UsageReading {
    pub(in crate::mestari) step: StepUsage,
    pub(in crate::mestari) limited: bool,
}

/// One tiny Claude Code session, only to read the account's usage window (see
/// [`usage_check_result`]).
pub(in crate::mestari) fn usage_check(envs: &Path) -> Result<UsageReading> {
    let result = usage_check_result(envs)?;
    let none = Models::default();
    Ok(UsageReading {
        step: StepUsage::from_result("usage-check", None, &none, "usage-check", &result),
        limited: result["api_error_status"].as_u64() == Some(429),
    })
}

/// Claude Code's result as a round keeps it: [`clip_json`]; when that is still over
/// [`KEPT_MAX`] bytes, its fields that aren't lists or objects plus [`KEPT_ALWAYS`]; and when
/// even that is over, [`KEPT_ALWAYS`] and the plain fields reading a limit needs. The last is
/// about `KEPT_ALWAYS`' clipped size at most, since Claude Code's `rate_limit_info` is small.
pub(in crate::mestari) fn kept_result(result: &Value) -> Value {
    let size = |v: &Value| serde_json::to_string(v).map_or(0, |s| s.len());
    let clipped = clip_json(result);
    if size(&clipped) <= KEPT_MAX {
        return clipped;
    }
    let Value::Object(map) = clipped else {
        return clipped;
    };
    let plain: serde_json::Map<String, Value> = map
        .iter()
        .filter(|(k, v)| KEPT_ALWAYS.contains(&k.as_str()) || !(v.is_array() || v.is_object()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if size(&Value::Object(plain.clone())) <= KEPT_MAX {
        return Value::Object(plain);
    }
    Value::Object(
        map.into_iter()
            .filter(|(k, _)| KEPT_ALWAYS.contains(&k.as_str()) || KEPT_PLAIN.contains(&k.as_str()))
            .collect(),
    )
}

/// What a kept result always keeps: the window and what the step spent.
const KEPT_ALWAYS: [&str; 3] = ["rate_limit_info", "usage", "modelUsage"];

/// The plain fields reading a limit needs, kept when nothing else fits.
const KEPT_PLAIN: [&str; 7] = [
    "type",
    "subtype",
    "is_error",
    "api_error_status",
    "result",
    "resets_at",
    "total_cost_usd",
];

/// The most bytes of Claude Code's result a round keeps whole.
pub(in crate::mestari) const KEPT_MAX: usize = 32 * 1024;

/// `value` with every string [`clip`]ped and every list cut to its last [`CLIP_ITEMS`] items:
/// the same shape, bounded, for a result kept in the log that never shrinks.
pub(in crate::mestari) fn clip_json(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(clip(s)),
        Value::Array(items) => Value::Array(
            items[items.len().saturating_sub(CLIP_ITEMS)..]
                .iter()
                .map(clip_json)
                .collect(),
        ),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), clip_json(v))).collect())
        }
        other => other.clone(),
    }
}

/// How many items of a list [`clip_json`] keeps.
pub(in crate::mestari) const CLIP_ITEMS: usize = 20;

#[cfg(test)]
mod tests;
