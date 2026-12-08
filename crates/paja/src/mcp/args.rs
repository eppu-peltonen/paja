//! The arguments each MCP tool takes. Their doc comments are the tools' parameter
//! descriptions.

use std::path::PathBuf;

use anyhow::Result;
use rmcp::schemars;
use serde::Deserialize;

/// The checkout a tool acts on: `repo`, or the server's directory. Absolute, so errors name the
/// real directory rather than `.`.
pub(super) fn checkout(repo: Option<String>) -> Result<PathBuf> {
    Ok(std::path::absolute(PathBuf::from(
        repo.unwrap_or_else(|| ".".into()),
    ))?)
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CreateArgs {
    /// Environment name: 1-40 characters of a-z, 0-9 and '-'. The branch is `paja/<name>`.
    pub(super) name: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// Commit, branch or tag to start from. Defaults to the repository's HEAD.
    pub(super) base: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct NameArgs {
    /// Environment name.
    pub(super) name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RemoveArgs {
    /// Environment name.
    pub(super) name: String,
    /// Discard uncommitted changes in the worktree.
    #[serde(default)]
    pub(super) force: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RepoArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RepoNameArgs {
    /// The repository, `owner/name`, as Paja Desk lists it.
    pub(super) repo: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HuoltoArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// The axis of .paja/huolto to run, by its slug. Leave it out to run every axis that is due.
    pub(super) axis: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HuoltoStatusArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// Only this axis, by its slug. Leave it out for every axis the record has.
    pub(super) axis: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct HuoltoCloseArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// The open problem's id, as huolto_status shows it, such as `design-3`.
    pub(super) id: String,
    /// Why it is closed.
    pub(super) note: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StructureArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// The ref or commit to read the rules from and compare with. Defaults to the default
    /// branch as last fetched.
    pub(super) base: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UsageArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// Only this work item.
    pub(super) item: Option<u64>,
    /// Only steps recorded on or after this UTC date (YYYY-MM-DD).
    pub(super) since: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// List the work items of every repository, each with its repository.
    #[serde(default)]
    pub(super) all: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct NumberArgs {
    /// The GitHub issue number, in the repository of the checkout.
    pub(super) number: u64,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetArgs {
    /// The GitHub issue number, in the repository of the checkout.
    pub(super) number: u64,
    /// queued, active, landed, escalated or waiting.
    pub(super) status: String,
    /// Why, for example the question an escalation asks or what a waiting item waits for
    /// (required for waiting).
    pub(super) note: Option<String>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AnswerArgs {
    /// The GitHub issue number of an escalated item.
    pub(super) number: u64,
    /// The answer: recorded for the next run and posted as a comment on the issue.
    pub(super) text: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DiscussArgs {
    /// The GitHub issue number of an escalated item.
    pub(super) number: u64,
    /// A question about the item, or what Paja should do.
    pub(super) text: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DraftArgs {
    /// What the person wants built, in their own words. Optional when `from` is given, where it
    /// steers the draft.
    #[serde(default)]
    pub(super) text: Option<String>,
    /// Draft from this open issue of the repository (an outside idea): its title and body
    /// reach the agent as data, and the draft links it and credits its author.
    #[serde(default)]
    pub(super) from: Option<u64>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FileArgs {
    /// The issue's title.
    pub(super) title: String,
    /// The issue's body: what to build and the acceptance criteria.
    #[serde(default)]
    pub(super) body: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProjectStartArgs {
    /// The new project's name, checked as `init` with `new` checks it.
    pub(super) name: String,
    /// The project's folder; the name in the server's directory when missing. Empty or missing.
    pub(super) dir: Option<String>,
    /// What the project is, in a few words. At least one of `about` and `spec` is needed.
    pub(super) about: Option<String>,
    /// A spec file (Markdown, at most 60,000 characters) the interview reads.
    pub(super) spec: Option<String>,
    /// Languages or frameworks the person prefers, if any.
    #[serde(default)]
    pub(super) prefer: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProjectAnswerArgs {
    /// The interview's project name.
    pub(super) name: String,
    /// The answers by question id: {"q1": {"accept": true}, "q2": {"pick": 1}, "q3": {"text":
    /// "..."}}, with optional "rest": "recommend" and "changed": {"s1": "..."}; `{}` goes on
    /// after a step that stopped.
    pub(super) answers: serde_json::Value,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProjectShowArgs {
    /// The interview's project name; leave it out for the interview started last.
    pub(super) name: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProjectMakeArgs {
    /// The interview's project name.
    pub(super) name: String,
    /// What to change in the plan, in the person's words: Mestari revises it and nothing is made.
    pub(super) note: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RecommendArgs {
    /// What the person is building, in their words.
    pub(super) building: String,
    /// Languages or frameworks the person prefers, if any. They win unless one is a poor fit.
    #[serde(default)]
    pub(super) prefer: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct InitArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// When the repository has no workflow, write one that runs the checks on pull requests.
    #[serde(default)]
    pub(super) ci: bool,
    /// Write the files again on the branch although .paja/checks is on the default branch.
    #[serde(default)]
    pub(super) force: bool,
    /// Don't run the detection agent: use the built-in table of known files (Rust, Node, Python,
    /// Go).
    #[serde(default)]
    pub(super) no_agent: bool,
    /// Start a new project instead: the name of a local git project to make, with a walking
    /// skeleton committed; nothing reaches GitHub. Needs `stack` (call `init_recommend` first to
    /// choose one); `repo`, `ci`, `force` and `no_agent` are not used.
    pub(super) new: Option<String>,
    /// With `new`: any language or framework, or several separated by commas (`go, typescript`);
    /// a single rust, node or python has a built-in skeleton.
    pub(super) stack: Option<String>,
    /// With `new`: the directory to create it in (default: the name, in the server's directory).
    pub(super) dir: Option<String>,
    /// Connect the local project at `repo` to this GitHub repository the person created
    /// (`owner/name` or its URL; empty): set `origin`, push the current branch and create the
    /// work labels. `ci`, `force` and `no_agent` are not used.
    pub(super) connect: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WorkersArgs {
    /// The number of workers, 0 to 32 (0 lets the busy workers finish and starts none). Leave
    /// it out to show the current number.
    pub(super) workers: Option<u32>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

/// The arguments of `pool_lanes`, the deprecated old name of `pool_workers`.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct OldWorkersArgs {
    /// The number of workers, as `pool_workers`'s `workers` (its name before the rename).
    pub(super) lanes: Option<u32>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SettingsSetArgs {
    /// The setting's name: session-limit, weekly-limit, check-every, notifications or push-url.
    pub(super) key: String,
    /// Its new value as text (a number for the limits and check-every; auto, desktop or off for
    /// notifications; an https:// URL for push-url). Leave it out to put the setting back to
    /// its default.
    pub(super) value: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ModelSetArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    pub(super) repo: Option<String>,
    /// The role: build, fix, review, re-review, review-2, triage, plan, arbiter, spec or survey.
    pub(super) role: String,
    /// The model: an alias (fable, opus, sonnet, haiku) or a full model name. Leave it out to
    /// put the role back to the repository's .paja/models.
    pub(super) model: Option<String>,
    /// The effort: low, medium, high, xhigh or max. Leave it out for the model's own.
    pub(super) effort: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LogArgs {
    /// Only the last N events.
    pub(super) limit: Option<usize>,
}
