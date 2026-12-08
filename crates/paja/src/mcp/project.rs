//! A new project's tools: the stacks it could use (`init_recommend`) and Mestari's planning
//! interview (`project_start`, `project_answer`, `project_show`) and the project it plans
//! (`project_make`).

use std::path::PathBuf;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::args::{
    ProjectAnswerArgs, ProjectMakeArgs, ProjectShowArgs, ProjectStartArgs, RecommendArgs,
};
use super::{call, PajaMcp};

#[tool_router(router = project_router, vis = "pub(super)")]
impl PajaMcp {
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
        description = "Start Mestari's planning interview for a new project (paja project start), before it is made: checks the name and folder as init with new does, records interview.started and runs the first round, an agent on the interview role with no tools and no repository. Mestari asks only product and intent questions, at most 6 a round, each with a recommended option, and settles what the spec already answers. One interview per folder and name. At least one of about and spec is needed. Returns the same JSON as project_show."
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

    #[tool(
        description = "Answer the open round of a new project's interview (paja project answer): records interview.answered and runs the next round, or writes the plan (3 to 8 issues in build order, with Mestari's technical choices) when nothing is left open; after round 8, or with rest: recommend, the open questions take Mestari's recommendations. Returns the same JSON as project_show."
    )]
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
        description = "A new project's interview as it stands (paja project show), read from the event log; no agent runs. Without name, the interview started last. Returns {name, dir, state (asking, stopped, planned or made; stopped: a step's agent failed, and project_answer with answers {} goes on), spec_answers: [{id, title, answer, quote}], decisions: [{id, title, answer, by (person, spec or mestari), why}], round (while asking: {number, questions: [{id, title, body, options, recommended (from 0), kind (product or intent), requires}]}), plan (once planned: {summary, users, stories, out_of_scope, decisions, stacks, issues: [{title, body, depends_on}]}), cost_usd}."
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
}
