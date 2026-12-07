//! Huolto's tools: the runs of its axes (`huolto`, `survey`) and the record of the problems they
//! found (`huolto_status`, `huolto_close`).

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::args::{checkout, HuoltoArgs, HuoltoCloseArgs, HuoltoStatusArgs, RepoArgs};
use super::{call, on_checkout, PajaMcp};

#[tool_router(router = huolto_router, vis = "pub(super)")]
impl PajaMcp {
    #[tool(
        description = "Huolto, Paja's standing check of the whole codebase (paja huolto), one axis at a time. Each axis of .paja/huolto on the default branch (`axis <slug>`, `paths <glob>...`, `rules <path>[#<heading>]`, `measure findings | command <program> <args>...`; without the file one axis, design: CLAUDE.md's design rules section, else Paja's design rules, over the whole tree) has one read-only agent on the survey role read the files its paths cover against its standard, given the structure report and churn within those paths, and draft at most three changes worth making, worst first; an empty list means nothing is worth doing. Each finding is {rule, title, why, paths, evidence, cost, spec}, why being why it is worth doing in plain words (the problem or risk found, with the files that show it, then what fixing it gains), which leads the issue, and spec being a drafted spec's body ending with a Touches: line, filed as a GitHub issue titled `Huolto: <title>` with no label, so it isn't work until the person adds the work label; one an open Huolto: or Survey: issue already has (same title) isn't filed again. Each finding's issue is {state: filed | already_open, url} or {state: failed, error}. The same session lists every problem it finds, one per place, which a second session on the huolto-compare role matches to the record of earlier runs (see huolto_status). With axis: runs it and returns {repo, base, findings, measured (only for a measure command), measure, new, seen, gone, too_big (only when the axis was too big to look at, and nothing was recorded)}. Without: runs every due axis (a week after its last run, with ten landings since that touched its paths) and returns {repo, runs: [{axis, survey} | {axis, error}]}. Records huolto.ran per run and sends one notice when it filed or failed to file any; a second run in the repository while one runs is refused."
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

    #[tool(
        description = "Huolto's record of the problems its runs found (paja huolto status), replayed from the event log alone: {repo, axes: [{axis, open: [{id, class, locus, summary, rule, found, seen}], measures: [{base, ts_ms, measure, new, seen, gone}]}]}, each axis the log has a record of in the order it first appears, or only `axis`. found and seen are the default branch's commits a problem was first found and last seen at; measures are the axis's last 20 runs, newest last, measure being the count of problems the run's look listed (or what the axis's measure command printed; null when the axis was too big to look at). Each run lists every problem in its axis's paths, one per place; a second fresh session matches the list to the record (same or new) and checks each open problem the list left out (gone or still there), and Paja records huolto.found, huolto.seen and huolto.gone."
    )]
    async fn huolto_status(
        &self,
        Parameters(args): Parameters<HuoltoStatusArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = checkout(args.repo)?;
            let status = crate::mestari::huolto_status(&home, &repo, args.axis.as_deref())?;
            Ok(serde_json::to_value(status)?)
        })
        .await
    }

    #[tool(
        description = "Close an open Huolto problem by hand, with a note saying why (paja huolto close), recorded as huolto.closed; a later run that finds it again reopens it. Returns {repo, axis, id, note}. An id that isn't an open problem, or an empty note, changes nothing and is an error saying what to do."
    )]
    async fn huolto_close(
        &self,
        Parameters(args): Parameters<HuoltoCloseArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let repo = checkout(args.repo)?;
            let closed = crate::mestari::huolto_close(&home, &repo, &args.id, &args.note)?;
            Ok(serde_json::to_value(closed)?)
        })
        .await
    }
}
