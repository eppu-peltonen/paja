//! Mestari writes the plan: the plan agent's step, for the first plan and for a revision after the
//! person's note, recorded as `interview.planned`.

use anyhow::Result;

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
            note: None,
        };
        record_spent(home, tree::EV_PLANNED, &planned);
    };
    let schema = prompt::plan_schema();
    let (answer, step) = run::<PlanAnswer>(home, prompt, &schema)
        .map_err(|stop| stop.recorded(failed, name, what, &again))?;
    let plan = match prompt::plan(tree, answer) {
        Ok(plan) => plan,
        Err(err) => {
            let stop = Stop {
                spent: Some(Box::new(step)),
                why: format!("{err:#}"),
            };
            return Err(stop.recorded(failed, name, what, &again));
        }
    };
    let planned = Planned {
        interview: tree.id,
        plan: Some(plan),
        step: Some(step),
        note: note.map(str::to_string),
    };
    record(home, tree, tree::EV_PLANNED, &planned)
}
