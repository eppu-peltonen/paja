//! The MCP server: the same core functions as the CLI, as tools over stdio.
//!
//! Claude Code starts `paja mcp` from the project directory, so a tool's `repo` defaults to the
//! server's working directory, as `--repo .` does for the CLI. Each tool returns the same JSON
//! as the matching `paja --json` command; a failure is a tool error whose text is
//! `{"error": "..."}`, so an agent reads both the same way.

use std::path::PathBuf;

use anyhow::Result;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ahjo::{self, CreateOptions};
use crate::home::Home;
use crate::jono;

#[derive(Clone)]
pub struct PajaMcp {
    home: Home,
    #[allow(dead_code)] // read by the code #[tool_handler] generates
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CreateArgs {
    /// Environment name: 1-40 characters of a-z, 0-9 and '-'. The branch is `paja/<name>`.
    name: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// Commit, branch or tag to start from. Defaults to the repository's HEAD.
    base: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct NameArgs {
    /// Environment name.
    name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RemoveArgs {
    /// Environment name.
    name: String,
    /// Discard uncommitted changes in the worktree.
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RepoArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StructureArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// The ref or commit to read the rules from and compare with. Defaults to the default
    /// branch as last fetched.
    base: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UsageArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// Only this work item.
    item: Option<u64>,
    /// Only steps recorded on or after this UTC date (YYYY-MM-DD).
    since: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ListArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// List the work items of every repository, each with its repository.
    #[serde(default)]
    all: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct NumberArgs {
    /// The GitHub issue number, in the repository of the checkout.
    number: u64,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetArgs {
    /// The GitHub issue number, in the repository of the checkout.
    number: u64,
    /// queued, active, landed, escalated or waiting.
    status: String,
    /// Why, for example the question an escalation asks or what a waiting item waits for
    /// (required for waiting).
    note: Option<String>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AnswerArgs {
    /// The GitHub issue number of an escalated item.
    number: u64,
    /// The answer: recorded for the next run and posted as a comment on the issue.
    text: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DiscussArgs {
    /// The GitHub issue number of an escalated item.
    number: u64,
    /// A question about the item, or what Paja should do.
    text: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DraftArgs {
    /// What the person wants built, in their own words. Optional when `from` is given, where it
    /// steers the draft.
    #[serde(default)]
    text: Option<String>,
    /// Draft from this open issue of the repository (an outside idea): its title and body
    /// reach the agent as data, and the draft links it and credits its author.
    #[serde(default)]
    from: Option<u64>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct FileArgs {
    /// The issue's title.
    title: String,
    /// The issue's body: what to build and the acceptance criteria.
    #[serde(default)]
    body: String,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RecommendArgs {
    /// What the person is building, in their words.
    building: String,
    /// Languages or frameworks the person prefers, if any. They win unless one is a poor fit.
    #[serde(default)]
    prefer: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct InitArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// When the repository has no workflow, write one that runs the checks on pull requests.
    #[serde(default)]
    ci: bool,
    /// Write the files again on the branch although .paja/checks is on the default branch.
    #[serde(default)]
    force: bool,
    /// Don't run the detection agent: use the built-in table of known files (Rust, Node, Python,
    /// Go).
    #[serde(default)]
    no_agent: bool,
    /// Start a new project instead: the name of a GitHub repository to create under the
    /// signed-in account. Needs `stack` (call `init_recommend` first to choose one); `repo`, `ci`,
    /// `force` and `no_agent` are not used.
    new: Option<String>,
    /// With `new`: any language or framework; rust, node and python have a built-in skeleton.
    stack: Option<String>,
    /// With `new`: make the repository public (default: private).
    #[serde(default)]
    public: bool,
    /// With `new`: the directory to clone into (default: the name, in the server's directory).
    dir: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WorkersArgs {
    /// The number of workers, 0 to 32 (0 lets the busy workers finish and starts none). Leave
    /// it out to show the current number.
    workers: Option<u32>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

/// The arguments of `pool_lanes`, the deprecated old name of `pool_workers`.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct OldWorkersArgs {
    /// The number of workers, as `pool_workers`'s `workers` (its name before the rename).
    lanes: Option<u32>,
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SettingsSetArgs {
    /// The setting's name: session-limit, weekly-limit, check-every, notifications or push-url.
    key: String,
    /// Its new value as text (a number for the limits and check-every; auto, desktop or off for
    /// notifications; an https:// URL for push-url). Leave it out to put the setting back to
    /// its default.
    value: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ModelSetArgs {
    /// Any path inside the repository. Defaults to the directory the server runs in.
    repo: Option<String>,
    /// The role: build, fix, review, re-review, review-2, triage, plan or arbiter.
    role: String,
    /// The model: an alias (fable, opus, sonnet, haiku) or a full model name. Leave it out to
    /// put the role back to the repository's .paja/models.
    model: Option<String>,
    /// The effort: low, medium, high, xhigh or max. Leave it out for the model's own.
    effort: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LogArgs {
    /// Only the last N events.
    limit: Option<usize>,
}

/// The checkout a tool acts on: `repo`, or the server's directory. Absolute, so errors name the
/// real directory rather than `.`.
fn checkout(repo: Option<String>) -> Result<PathBuf> {
    Ok(std::path::absolute(PathBuf::from(
        repo.unwrap_or_else(|| ".".into()),
    ))?)
}

/// Run blocking core work (git, the home lock) off the async runtime, and shape the result
/// the way `paja --json` prints it, old keys of renamed fields included
/// ([`crate::compat::with_old_keys`]).
async fn call(work: impl FnOnce() -> Result<Value> + Send + 'static) -> Result<String, String> {
    call_as_is(move || work().map(crate::compat::with_old_keys)).await
}

/// [`call`] without the old keys: for `log`, which returns events as written.
async fn call_as_is(
    work: impl FnOnce() -> Result<Value> + Send + 'static,
) -> Result<String, String> {
    let outcome = tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| anyhow::anyhow!("the tool stopped unexpectedly: {err}"))
        .and_then(|r| r);
    match outcome {
        Ok(value) => Ok(value.to_string()),
        Err(err) => Err(json!({ "error": format!("{err:#}") }).to_string()),
    }
}

#[tool_router]
impl PajaMcp {
    pub fn new(home: Home) -> Self {
        Self {
            home,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Ahjo: create an isolated environment, a git worktree on branch paja/<name> with its own block of 100 ports. A branch kept from an earlier environment of the same name is resumed. Names shaped like the ones Paja gives its own environments (`<repo>-<hash>-work-<n>`, `<repo>-<hash>-plan-<n>`, `<repo>-<hash>-talk-<n>`, `<repo>-<hash>-triage`, `<repo>-<hash>-draft`, `work-<n>`, `plan-<n>`) are refused."
    )]
    async fn env_create(&self, Parameters(args): Parameters<CreateArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            // Absolute, so errors name the real directory rather than `.`.
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            let env = ahjo::create_by_person(
                &home,
                CreateOptions {
                    name: &args.name,
                    repo: &repo,
                    base: args.base.as_deref(),
                },
            )?;
            Ok(serde_json::to_value(env)?)
        })
        .await
    }

    #[tool(description = "Ahjo: list environments.")]
    async fn env_list(&self) -> Result<String, String> {
        let home = self.home.clone();
        call(move || Ok(serde_json::to_value(ahjo::list(&home)?)?)).await
    }

    #[tool(description = "Ahjo: show one environment: its path, branch, base commit and ports.")]
    async fn env_show(&self, Parameters(args): Parameters<NameArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || Ok(serde_json::to_value(ahjo::get(&home, &args.name)?)?)).await
    }

    #[tool(
        description = "Ahjo: remove an environment's worktree. Its branch is kept. Refuses uncommitted changes unless force is true."
    )]
    async fn env_remove(&self, Parameters(args): Parameters<RemoveArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let env = ahjo::remove(&home, &args.name, args.force)?;
            Ok(serde_json::to_value(ahjo::RemoveReport::from(&env))?)
        })
        .await
    }

    #[tool(
        description = "Jono: import open GitHub issues with the repository's work label (.paja/labels on the default branch, factory when missing) into the work queue (uses gh). Removes the clean environment (worktree, not branch) of a parked item whose issue was closed, listed under freed; one it keeps is listed under kept with the reason."
    )]
    async fn work_sync(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            Ok(serde_json::to_value(jono::sync(&home, &repo)?)?)
        })
        .await
    }

    #[tool(
        description = "Jono: list the work items of the checkout's repository, oldest first, or of every repository with all. An escalated item carries `brief`: {about, happened, decision, options, recommended (index from 0), why}, what Mestari tells the person about the decision."
    )]
    async fn work_list(&self, Parameters(args): Parameters<ListArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let checkout = checkout(args.repo)?;
            let items = if args.all {
                jono::list_all_from(&home, &checkout)?
            } else {
                jono::list(&home, &jono::repo_name(&home, &checkout)?)?
            };
            Ok(serde_json::to_value(items)?)
        })
        .await
    }

    #[tool(
        description = "Jono: show one work item of the checkout's repository by its issue number. An active item also carries `run`: its latest run's environment, round, current step and what each finished round spent. An escalated item carries `brief`: {about, happened, decision, options, recommended (index from 0), why}, what Mestari tells the person about the decision."
    )]
    async fn work_show(&self, Parameters(args): Parameters<NumberArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            jono::show(&home, &name, args.number)
        })
        .await
    }

    #[tool(
        description = "Mestari: one work item's run record, rebuilt from the event log alone (no gh, no git): the spec issue and whether paja work draft drafted it, the plan and how the pool admitted it (and any drift), every run's rounds (each step's role and model, Vasara's checks, the files changed, each reviewer's verdict, the round's verdict, findings and whether the next round settled them, what each step spent), arbiter decisions, escalations with their briefs, talk and the person's answers, discarded steps, failures, reverts, the landing and the spend per role and model, plus all of it as `markdown`, and `published`: that Markdown as Paja publishes it in one comment on the item's pull request or issue (redacted, oldest rounds cut to fit GitHub's comment limit). The same JSON as `paja --json work record`."
    )]
    async fn work_record(
        &self,
        Parameters(args): Parameters<NumberArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let path = checkout(args.repo)?;
            let name = jono::repo_name(&home, &path)?;
            crate::mestari::publish::shown(&home, &path, &name, args.number)
        })
        .await
    }

    #[tool(
        description = "Mestari: set the number of workers the repository's worker pool (paja run --workers) keeps busy, or show it without workers. A running pool reads it on its next tick; fewer workers let running items finish. The same JSON as `paja --json pool workers`."
    )]
    async fn pool_workers(
        &self,
        Parameters(args): Parameters<WorkersArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(crate::mestari::pool::workers(
                &home,
                &name,
                args.workers,
            )?)?)
        })
        .await
    }

    // The tool's name before workers were called workers, kept for one release so agents and
    // skills written for it keep working.
    #[tool(
        description = "Deprecated: the old name of pool_workers, kept for one release; use pool_workers. Takes `lanes` for `workers` and returns the same JSON."
    )]
    async fn pool_lanes(
        &self,
        Parameters(args): Parameters<OldWorkersArgs>,
    ) -> Result<String, String> {
        self.pool_workers(Parameters(WorkersArgs {
            workers: args.lanes,
            repo: args.repo,
        }))
        .await
    }

    #[tool(
        description = "Mestari: which files a work item will likely touch, which the worker pool admits it by: its Touches: line, else a short read-only planning agent's list. Recorded as pool.planned."
    )]
    async fn pool_plan(&self, Parameters(args): Parameters<NumberArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = checkout(args.repo)?;
            Ok(serde_json::to_value(crate::mestari::plan::plan(
                &home,
                &repo,
                args.number,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Mestari: check the account's usage window now with one tiny Claude Code session (no tools, the cheapest model), judged by the repository's usage limits, and record it. Returns the status, each window's used percent and reset time, and `hold` (what still holds new work back, or null). A window under its limit releases a usage pause, so a paused pool goes on."
    )]
    async fn pool_check_usage(
        &self,
        Parameters(args): Parameters<RepoArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = checkout(args.repo)?;
            Ok(serde_json::to_value(
                crate::mestari::pool::check_usage_now(&home, &repo)?,
            )?)
        })
        .await
    }

    #[tool(
        description = "Mestari: the repository's worker pool: running or stopped, its workers (item, stage, step, since when, spend, files), the items waiting and why, and the latest landings."
    )]
    async fn pool_status(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(crate::mestari::pool::status(
                &home, &name,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Mestari: the board, every work item as a card in the column of its state (backlog, ready, needs_you, running, done) with its stages (plan, build or fix, checks, review per round, land: done, now, failed or todo), spend and time; what the repository spent today and yesterday; the usage windows; each worker's recent activity; and the newest status changes."
    )]
    async fn pool_board(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(crate::mestari::board::board(
                &home, &name,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Mestari: what each work item and each day spent, from the recorded steps: per item the rounds, steps by role and model, tokens, turns, wall time and outcome; totals per day and overall; the median and 90th percentile per landed item. Steps whose usage couldn't be read are counted as unknown, never as zero. `item` keeps one item, `since` (YYYY-MM-DD, UTC) the steps from that date."
    )]
    async fn usage(&self, Parameters(args): Parameters<UsageArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            let report = crate::usage::report(&home, &name, args.item, args.since.as_deref())?;
            crate::usage::to_json(&report)
        })
        .await
    }

    #[tool(
        description = "Jono: the next item to work on in the checkout's repository (the oldest queued one), or null."
    )]
    async fn work_next(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(jono::next(&home, &name)?)?)
        })
        .await
    }

    #[tool(
        description = "Jono: take the next item of the checkout's repository and mark it active in one step, so two runs never share one. Null when nothing is queued."
    )]
    async fn work_claim(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(jono::claim(&home, &name)?)?)
        })
        .await
    }

    #[tool(
        description = "Jono: set an item's status (queued, active, landed, escalated or waiting), with an optional note. Escalated also labels the GitHub issue as waiting for an answer and sends a Posti notice (uses gh); waiting needs a note saying what the item waits for outside the factory, asks nobody, labels the issue <work>-waiting so no factory of any machine takes it, and takes an escalated item's needs-answer label off; queued takes the waiting label off and frees its claim. An escalated item can't be set to queued: use work_answer, so the next run gets the answer."
    )]
    async fn work_set(&self, Parameters(args): Parameters<SetArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let status = jono::parse_status(&args.status)?;
            let checkout = checkout(args.repo)?;
            let item = crate::mestari::set_status(
                &home,
                &checkout,
                args.number,
                status,
                args.note.as_deref(),
            )?;
            Ok(serde_json::to_value(item)?)
        })
        .await
    }

    #[tool(
        description = "Jono: answer an escalated item. Records the answer for Paja's next run (its agents get the question and answer) and queues the item again, then posts the answer as a comment on its GitHub issue (uses gh)."
    )]
    async fn work_answer(
        &self,
        Parameters(args): Parameters<AnswerArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            Ok(serde_json::to_value(jono::answer(
                &home,
                &repo,
                args.number,
                &args.text,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Mestari: talk an escalated item's question through with Mestari. One fresh read-only agent session reads the item, its brief, its latest rounds, the change on its branch and the talk so far, and replies; when the text says what Paja should do, `answer` is the answer it makes of it, which work_answer sends once the person confirms it. Returns {repo, number, said, reply, answer, cost_usd} and records it as work.discussed, so work_show lists the item's `talk`."
    )]
    async fn work_discuss(
        &self,
        Parameters(args): Parameters<DiscussArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            Ok(serde_json::to_value(crate::mestari::discuss(
                &home,
                &repo,
                args.number,
                &args.text,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Draft a spec issue from the person's few words (text): an agent on the spec role reads the default branch read-only and writes a title and a body (goal, what to do, out of scope, done-when checklist, assumptions, a Touches: line, the person's words quoted last). With from (an open issue number) it drafts from that issue, an outside idea whose title and body reach the agent only as data, and the body ends with `Drafted from #<n>, opened by <login>.`; text is then optional and steers the draft. Files nothing: show it to the person to edit, then work_file. Returns {repo, said, title, body, cost_usd, from}."
    )]
    async fn work_draft(&self, Parameters(args): Parameters<DraftArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            Ok(serde_json::to_value(crate::mestari::draft_from(
                &home,
                &repo,
                args.text.as_deref(),
                args.from,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Jono: file a new GitHub issue with the repository's work label (uses gh), for example an approved spec. The next sync queues it. Returns its url."
    )]
    async fn work_file(&self, Parameters(args): Parameters<FileArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = std::path::absolute(PathBuf::from(args.repo.unwrap_or_else(|| ".".into())))?;
            Ok(serde_json::to_value(jono::file(
                &home,
                &repo,
                &args.title,
                &args.body,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Set an existing repository up for Paja in one pull request: an agent on the init role detects the stacks (any language, each with its directory), checks, commands, toolchains and services, and Paja keeps only what files on the default branch back up (detected.dropped lists the rest; no_agent, or an agent that can't run, uses the built-in table for Rust, Node, Python and Go and says why in detected.fallback). Writes .paja/checks, commands, models and high-risk, adds CLAUDE.md (or a Working with Paja section), creates the work label (uses gh), pushes the branch paja/init and opens a pull request to the default branch. Refuses when .paja/checks is already on the default branch, unless force is true. With new (a repository name) and stack (any language or framework) it instead creates that GitHub repository, clones it (to dir, or the name) and pushes a walking skeleton as the first commit on the default branch, returning {repo, url, directory, stack, skeleton, files, next_steps}; skeleton is built-in for rust, node and python, and generated otherwise: an agent writes it, and nothing is committed or pushed unless every check passes."
    )]
    async fn init(&self, Parameters(args): Parameters<InitArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            if let Some(name) = args.new {
                let Some(stack) = args.stack else {
                    anyhow::bail!(
                        "`new` needs `stack` (a language or framework, such as rust, node, python \
                         or go); call `init_recommend` first \
                         to get options"
                    );
                };
                let report = crate::init::run_new(
                    &home,
                    &std::env::current_dir()?,
                    crate::init::NewOptions {
                        name,
                        stack,
                        private: !args.public,
                        dir: args.dir.map(PathBuf::from),
                    },
                )?;
                return Ok(serde_json::to_value(report)?);
            }
            let report = crate::init::run(
                &home,
                &checkout(args.repo)?,
                crate::init::Options {
                    ci: args.ci,
                    force: args.force,
                    no_agent: args.no_agent,
                },
            )?;
            Ok(serde_json::to_value(report)?)
        })
        .await
    }

    #[tool(
        description = "Recommend stacks for a project that doesn't exist yet (paja init --recommend): an agent on the init role, with no repository to read, takes what the person is building and the languages or frameworks they prefer (preferences win unless one is a poor fit, and then why says so) and returns {recommendations: [{stack, why, tradeoffs, skeleton}], questions}: one to three options, best first. skeleton is built-in for rust, node and python, and generated otherwise. Changes nothing; pass the chosen stack to init with new."
    )]
    async fn init_recommend(
        &self,
        Parameters(args): Parameters<RecommendArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::init::recommend(
                &home,
                &args.building,
                &args.prefer,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Check that a paja run of the repository can start, starting nothing (`paja run --check`). Each check belongs to the part it is about: Jono (gh, its sign-in, the work label), Ahjo (git, the checkout, left-over environments, the sandbox), Mestari (claude, the deny-list hook, the usage window, write access, .paja/models), Vasara (.paja/checks, CI) and Paja (the home folder). Returns {checks: [{part, name, status (ok, warning or failed), detail, fix}], ok, help}."
    )]
    async fn run_check(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::mestari::ready::check(
                &home,
                &checkout(args.repo)?,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "The old name of run_check, kept for plugin skills written before it; use run_check. Returns the same JSON."
    )]
    async fn doctor(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        self.run_check(Parameters(args)).await
    }

    #[tool(
        description = "After Paja stopped because git's configuration changed during a run (a tamper stop): record that a person has checked and restored the files it named, so Paja runs git and gh in this repository again. The same as `paja run --tamper-checked`, without starting a run; call it only when the person says they checked. Returns {repo, was_locked}; was_locked false means no tamper stop held the repository and nothing was recorded."
    )]
    async fn tamper_checked(
        &self,
        Parameters(args): Parameters<RepoArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::ahjo::tamper_checked(
                &home,
                &checkout(args.repo)?,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Kaava: the harness files every agent works from, all read from one commit of the repository's default branch as last fetched. Returns {commit, branch, files: [{path, present, entries}] (CLAUDE.md, .paja/checks, .paja/high-risk, .paja/structure, .paja/models, .paja/commands, .paja/labels, .paja/queue, .paja/ci, .paja/notify, .paja/setup; entries counts the lines that aren't blank or # comments, every non-blank line for CLAUDE.md and the roles for .paja/models; a missing file means Paja's defaults), roles: [{role, model, set_in, file_model}], the roles Paja knows that .paja/models names, in file order (the first line of each), then those only Paja's settings choose a model for; model is what the role runs on, set_in says where it comes from (models: the file, settings: chosen in Paja's settings for this repository) and file_model is the file's model for it, null when the file has no line}."
    )]
    async fn kaava(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::kaava::summary(
                &home,
                &checkout(args.repo)?,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Vasara's structure check, as `paja structure` runs it: the checkout's HEAD judged by the rules in .paja/structure on base, the default branch as last fetched unless given: `file-lines <most lines> <path glob>...` (the first matching glob decides a file's budget), `forbid <path glob> [!<path glob>...] <regex> -- <fix>` (the lines the regex matches, a line at a time, in the files the glob matches and no ! glob does) and `skip-from <regex>` (in every file, lines from the first match on are left out of every forbid count). A file over its budget fails when it is new, was within the budget on base, or grew; one already over on base that didn't grow is inherited and passes. A forbid rule fails when its count over the tree is higher than on base; one above zero that didn't rise is inherited. Returns {base (the commit), rules: [{rule: file-lines, budget, globs} | {rule: forbid, glob, except, pattern, fix} | {rule: skip-from, pattern}], failed: [...], inherited: [...]}, each finding a file {path, budget, base_lines, lines} (base_lines null for a new file) or a forbid rule {rule, fix, base_count, count, added: [{path, line}]}. A line of .paja/structure Paja can't read is an error naming the line."
    )]
    async fn structure(
        &self,
        Parameters(args): Parameters<StructureArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::structure::report(
                &home,
                &checkout(args.repo)?,
                args.base.as_deref(),
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Triage the open follow-up issues: one cheap agent reading the default branch sorts each into keep, duplicate of #N, already fixed (with the commit or file that shows it) or not worth doing. Duplicates and already-fixed issues are closed with a comment giving the reason and the evidence; not-worth-doing ones are only listed. A duplicate's original gets a comment naming it; a note that failed is tried again by later passes. Returns {repo, base, items: [{number, title, verdict, duplicate_of, evidence, reason, closed, error}], closed, not_worth_doing, retried_notes: [{number, on, error}] (left out when empty)}."
    )]
    async fn triage(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::mestari::triage(
                &home,
                &checkout(args.repo)?,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Paja's settings for this machine, as `paja --json settings` prints them: {settings: [{key, value, default, takes, about}]}, value null when the setting is at its default. session-limit and weekly-limit are the used shares (percent) of the session and weekly usage windows from which Mestari starts no build (set, they win over .paja/models); check-every the minutes between checks for work when Paja Desk keeps a run going; notifications (auto, desktop, off) and push-url how notices reach the person."
    )]
    async fn settings(&self) -> Result<String, String> {
        let home = self.home.clone();
        call(move || Ok(serde_json::to_value(crate::settings::show(&home)?)?)).await
    }

    #[tool(
        description = "Change one of Paja's settings (see the settings tool), or with no value put it back to its default, as `paja settings set` and `paja settings reset` do. Returns every setting, as the settings tool does. A value the setting doesn't take changes nothing and is an error saying what it takes."
    )]
    async fn settings_set(
        &self,
        Parameters(args): Parameters<SettingsSetArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(crate::settings::set(
                &home,
                &args.key,
                args.value.as_deref(),
            )?)?)
        })
        .await
    }

    #[tool(
        description = "The model each agent role runs on in this repository as chosen in Paja's settings (`paja settings models`), which wins over the role's line in the repository's .paja/models: {repo, roles: [{role, model, effort, about}], suggested, efforts}, model null when the role follows .paja/models. The choices are kept in Paja's home, out of reach of the change under review."
    )]
    async fn models(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = crate::jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(crate::settings::show_models(
                &home, &name,
            )?)?)
        })
        .await
    }

    #[tool(
        description = "Choose the model (and optionally the effort) an agent role runs on in this repository, over its .paja/models line, or with no model put the role back to the file, as `paja settings model` does. Returns the repository's choices, as the models tool does. A role, model or effort Paja doesn't take changes nothing and is an error saying what it takes."
    )]
    async fn models_set(
        &self,
        Parameters(args): Parameters<ModelSetArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let name = crate::jono::repo_name(&home, &checkout(args.repo)?)?;
            Ok(serde_json::to_value(crate::settings::set_model(
                &home,
                &name,
                &args.role,
                args.model.as_deref(),
                args.effort.as_deref(),
            )?)?)
        })
        .await
    }

    #[tool(description = "Show the event log, oldest first.")]
    async fn log(&self, Parameters(args): Parameters<LogArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call_as_is(move || Ok(serde_json::to_value(home.events().tail(args.limit)?)?)).await
    }
}

#[tool_handler]
impl ServerHandler for PajaMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("paja", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Paja's core: Ahjo environments (env_*), Jono's work queue (work_*) and the event log (log). \
                 Every result is the JSON that `paja --json` prints.",
            )
    }
}

/// Serve MCP on stdin and stdout until the client disconnects.
pub fn serve(home: Home) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let service = PajaMcp::new(home)
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|err| anyhow::anyhow!("starting the MCP server on stdio: {err}"))?;
        service
            .waiting()
            .await
            .map_err(|err| anyhow::anyhow!("MCP server stopped: {err}"))?;
        Ok(())
    })
}
