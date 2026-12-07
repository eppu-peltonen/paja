//! Huolto's tools: the runs of its axes (`huolto`, `survey`).

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::args::{checkout, HuoltoArgs, RepoArgs};
use super::{call, on_checkout, PajaMcp};

#[tool_router(router = huolto_router, vis = "pub(super)")]
impl PajaMcp {
    #[tool(
        description = "Huolto, Paja's standing check of the whole codebase (paja huolto), one axis at a time. Each axis of .paja/huolto on the default branch (`axis <slug>`, `paths <glob>...`, `rules <path>[#<heading>]`, `measure findings | command <program> <args>...`; without the file one axis, design: CLAUDE.md's design rules section, else Paja's design rules, over the whole tree) has one read-only agent on the survey role read the files its paths cover against its standard, given the structure report and churn within those paths, and draft at most three changes worth making, worst first; an empty list means nothing is worth doing. Each finding is {rule, title, why, paths, evidence, cost, spec}, why being why it is worth doing in plain words (the problem or risk found, with the files that show it, then what fixing it gains), which leads the issue, and spec being a drafted spec's body ending with a Touches: line, filed as a GitHub issue titled `Huolto: <title>` with no label, so it isn't work until the person adds the work label; one an open Huolto: or Survey: issue already has (same title) isn't filed again. Each finding's issue is {state: filed | already_open, url} or {state: failed, error}. With axis: runs it and returns {repo, base, findings, measured (only for a measure command)}. Without: runs every due axis (a week after its last run, with ten landings since that touched its paths) and returns {repo, runs: [{axis, survey} | {axis, error}]}. Records huolto.ran per run and sends one notice when it filed or failed to file any; a second run in the repository while one runs is refused."
    )]
    async fn huolto(&self, Parameters(args): Parameters<HuoltoArgs>) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = checkout(args.repo)?;
            Ok(match args.axis {
                Some(axis) => serde_json::to_value(crate::mestari::huolto(&home, &repo, &axis)?)?,
                None => serde_json::to_value(crate::mestari::huolto_due(&home, &repo)?)?,
            })
        })
        .await
    }

    #[tool(
        description = "Survey the codebase (paja survey): the huolto tool with axis design. Returns the same JSON, {repo, base, findings}."
    )]
    async fn survey(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        on_checkout(&self.home, args.repo, crate::mestari::survey).await
    }
}
