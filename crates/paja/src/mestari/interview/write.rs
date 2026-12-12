//! Mestari writes the plan: the plan agent's step, for the first plan and for a revision after the
//! person's note, recorded as `interview.planned`.

use anyhow::Result;

use super::coverage::Gap;
use super::plan::Plan;
use super::prompt::{self, PlanAnswer};
use super::tree::{self, Planned, Tree};
use super::{after_a_stop, progress, record, record_spent, run, Stop};
use crate::home::Home;
use crate::run::StepUsage;

pub(super) fn write_plan(home: &Home, tree: &Tree) -> Result<()> {
    plan_step(home, tree, &prompt::plan_prompt(tree), None)
}

/// Have Mestari write the plan from `tree` as `prompt` asks, and record it: the plan, or a
/// revision of it that follows the person's `note`, the last of `tree`'s notes.
pub(super) fn plan_step(home: &Home, tree: &Tree, prompt: &str, note: Option<&str>) -> Result<()> {
    let name = &tree.started.name;
    let (doing, what, again) = match note {
        None => ("writes", "write the plan", after_a_stop(name)),
        Some(_) => (
            "revises",
            "revise the plan",
            format!(
                "send the note again with `paja project make {name} --note \"<what to change>\"`"
            ),
        ),
    };
    progress(&format!("project {name}: Mestari {doing} the plan"));
    let failed = |spent: Option<StepUsage>| {
        let planned = Planned {
            interview: tree.id,
            plan: None,
            step: spent,
            again: None,
            note: None,
        };
        record_spent(home, tree::EV_PLANNED, &planned);
    };
    let (plan, gaps, step) =
        answer(home, tree, prompt).map_err(|stop| stop.recorded(failed, name, what, &again))?;
    let (plan, again) = if gaps.is_empty() {
        (plan, None)
    } else {
        send_back(home, tree, prompt, &gaps, plan)
    };
    let planned = Planned {
        interview: tree.id,
        plan: Some(plan),
        step: Some(step),
        again,
        note: note.map(str::to_string),
    };
    record(home, tree, tree::EV_PLANNED, &planned)
}

/// One session of the plan agent asked `prompt`: the plan it wrote, the parts of the spec that
/// plan gives no place, and what the session spent.
fn answer(home: &Home, tree: &Tree, prompt: &str) -> Result<(Plan, Vec<Gap>, StepUsage), Stop> {
    let (answer, step) = run::<PlanAnswer>(home, prompt, &prompt::plan_schema())?;
    match prompt::plan(tree, answer) {
        Ok((plan, gaps)) => Ok((plan, gaps, step)),
        Err(err) => Err(Stop {
            spent: Some(Box::new(step)),
            why: format!("{err:#}"),
        }),
    }
}

/// `first`, a plan that gives the spec's parts in `gaps` no place, sent back to the plan agent
/// once with those parts listed: its second plan, or `first` when that session fails, each with
/// what is still not covered listed in it, and what the second session spent.
fn send_back(
    home: &Home,
    tree: &Tree,
    prompt: &str,
    gaps: &[Gap],
    first: Plan,
) -> (Plan, Option<StepUsage>) {
    let name = &tree.started.name;
    progress(&format!(
        "project {name}: the plan gives {} part(s) of the spec no place; Mestari is asked again",
        gaps.len()
    ));
    let (plan, spent) = match answer(home, tree, &prompt::cover_prompt(prompt, gaps)) {
        Ok((plan, _, step)) => (plan, Some(step)),
        Err(stop) => {
            progress(&format!(
                "project {name}: Mestari couldn't write the plan again: {}; the first plan is \
                 kept with the parts it leaves out listed",
                stop.why
            ));
            (first, stop.spent.map(|spent| *spent))
        }
    };
    if !plan.not_covered.is_empty() {
        progress(&format!(
            "project {name}: the plan still gives no place to {}; they are listed under Not \
             covered",
            plan.not_covered.join(", ")
        ));
    }
    (plan, spent)
}
