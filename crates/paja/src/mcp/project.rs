//! A new project's tools: Mestari's planning interview (`project_start`, `project_answer`,
//! `project_show`), the project it plans (`project_make`) and the made projects not yet connected
//! to GitHub (`project_unconnected`).

use std::path::PathBuf;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::args::{ProjectAnswerArgs, ProjectMakeArgs, ProjectShowArgs, ProjectStartArgs};
use super::{call, PajaMcp};
use crate::mestari::interview::{ITEMS, MAX_ROUNDS, MILESTONES};

/// `project_answer`'s description, its numbers taken from the interview's own limits.
fn answer_description() -> String {
    format!(
        "Answer the open round of a new project's interview (paja project answer): records \
         interview.answered and runs the next round, or writes the plan when nothing is left \
         open: {} to {} milestones in build order, each of {} to {} items, with Mestari's \
         technical choices and a coverage map of the spec's parts to the items that build them; \
         init's connect files only the first milestone. After round {MAX_ROUNDS}, or with rest: \
         recommend, the open questions take Mestari's recommendations. Returns the same JSON as \
         project_show.",
        MILESTONES.start(),
        MILESTONES.end(),
        ITEMS.start(),
        ITEMS.end(),
    )
}

#[tool_router(router = project_router, vis = "pub(super)")]
impl PajaMcp {
    #[tool(
        description = "Start Mestari's planning interview for a new project (paja project start), before it is made: checks the name and folder as init with new does, records interview.started and runs the first round, an agent on the interview role with no tools and no repository. Mestari asks product and intent questions, and for each part the product needs (storage, backend, frontend) whether the person prefers a technology, at most 6 a round, each with a recommended option, and settles what the spec already answers. One interview per folder and name. At least one of about and spec is needed. Returns the same JSON as project_show."
    )]
    async fn project_start(
        &self,
        Parameters(args): Parameters<ProjectStartArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let options = crate::init::ProjectOptions {
                name: args.name,
                dir: args.dir.map(PathBuf::from),
                about: args.about,
                spec: args.spec.map(PathBuf::from),
                prefer: args.prefer,
            };
            let cwd = std::env::current_dir()?;
            Ok(serde_json::to_value(crate::init::start_project(
                &home, &cwd, options,
            )?)?)
        })
        .await
    }

    #[tool(description = answer_description())]
    async fn project_answer(
        &self,
        Parameters(args): Parameters<ProjectAnswerArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let interview = crate::mestari::interview::answer(&home, &args.name, &args.answers)?;
            Ok(serde_json::to_value(interview)?)
        })
        .await
    }

    #[tool(
        description = "Make the project a new project's interview planned (paja project make): without note, records interview.made and makes the folder as init with new does for the plan's stacks (a built-in or generated skeleton), plus docs/plan.md (summary, users, stories, out of scope, decisions with who made each and why), docs/spec.md (the spec, unchanged) and a What this is paragraph at the top of CLAUDE.md, in one first commit on main. With note, Mestari revises the plan as the note asks (interview.planned again) and nothing is made. Refused before the plan exists and once made. Returns {interview (as project_show), project (as init with new returns it; null when only revised)}."
    )]
    async fn project_make(
        &self,
        Parameters(args): Parameters<ProjectMakeArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let made = crate::init::make_project(&home, &args.name, args.note.as_deref())?;
            Ok(serde_json::to_value(made)?)
        })
        .await
    }

    #[tool(
        description = "A new project's interview as it stands (paja project show), read from the event log; no agent runs. Without name, the interview started last. Returns {name, dir, state (asking, stopped, planned or made; stopped: a step's agent failed, and project_answer with answers {} goes on), spec_answers: [{id, title, answer, quote}], decisions: [{id, title, answer, by (person, spec or mestari), why}], round (while asking: {number, questions: [{id, title, body, options, recommended (from 0), kind (product, intent or preference), requires}]}), plan (once planned: {summary, users, stories, out_of_scope, decisions, stacks (the languages and frameworks its skeleton is made for), technologies (every technology it uses, for the person; its stacks in a plan written before it had them), rules (what every change keeps, written into every build issue), milestones: [{title, goal, items: [{title, build, done_when, spec (the spec headings it implements), depends_on, kind}]}], coverage (where each part of the spec is, in the spec's order; empty without a spec): [{part, where (the item that builds it as <milestone>.<item>, out of scope, or not built: <why>)}], not_covered (the spec's parts the plan left without a place)}), cost_usd}."
    )]
    async fn project_show(
        &self,
        Parameters(args): Parameters<ProjectShowArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let interview = crate::mestari::interview::show(&home, args.name.as_deref())?;
            Ok(serde_json::to_value(interview)?)
        })
        .await
    }

    #[tool(
        description = "The projects interviews made that aren't added to Paja's repositories yet (paja project unconnected), newest first, read from the event log: [{name, dir, connected}], only those whose folder still exists; connected is the GitHub repository it was connected to with its first milestone's issues filed, null before. Connect one with init's connect on its dir once the person has created an empty GitHub repository for it, which files its plan's first milestone as issues (a run files each next milestone when the one before it is done); work_sync in its dir then adds it and takes it off this list."
    )]
    async fn project_unconnected(&self) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            Ok(serde_json::to_value(
                crate::mestari::interview::unconnected(&home)?,
            )?)
        })
        .await
    }
}
