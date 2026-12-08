//! After the project is made and connected (`paja init --connect`): the plan's issues still to
//! file, redacted, and `interview.filed` for each one filed, so a second connect files only what
//! is missing. Filing them on the forge is `init`'s.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Result};

use super::make::public;
use super::tree::{Filed, PlannedIssue, Tree, EV_FILED};
use crate::home::Home;

/// The plan of a made project, its issues as they are filed.
#[derive(Debug, Clone)]
pub struct PlanIssues {
    /// The interview's name.
    pub name: String,
    /// The plan's issues in build order, title and body redacted; `depends_on` names earlier
    /// ones by their place in the plan, from 1.
    pub issues: Vec<PlannedIssue>,
    /// Those filed already, by their place in the plan: the issue's number and URL.
    pub filed: BTreeMap<usize, (u64, String)>,
    interview: u64,
}

/// The plan of the project made in `dir` from an interview, once it is made; None when no
/// interview made a project there.
pub fn of_project(home: &Home, dir: &Path) -> Result<Option<PlanIssues>> {
    let events = home.events().read_all()?;
    let Some(tree) = Tree::in_dir(&events, |started| same_dir(Path::new(started), dir)) else {
        return Ok(None);
    };
    let Some(plan) = tree.plan.as_ref().filter(|_| tree.made) else {
        return Ok(None);
    };
    let public = public(home, dir);
    let issues = plan
        .issues
        .iter()
        .map(|issue| PlannedIssue {
            title: public.redact(&issue.title),
            body: public.redact(&issue.body),
            depends_on: issue.depends_on.clone(),
        })
        .collect();
    Ok(Some(PlanIssues {
        name: tree.started.name.clone(),
        issues,
        filed: filed_of(&tree),
        interview: tree.id,
    }))
}

/// Record that the plan's issue at `place` (from 1) was filed as `number` at `url`:
/// `interview.filed`, refused when another connect recorded it meanwhile.
pub fn filed(home: &Home, plan: &PlanIssues, place: usize, number: u64, url: &str) -> Result<()> {
    let lock = home.lock()?;
    let events = home.events().read_all()?;
    let tree = Tree::named(&events, &plan.name)
        .filter(|tree| tree.id == plan.interview)
        .ok_or_else(|| anyhow!("the interview {} is no longer in the event log", plan.name))?;
    if let Some(earlier) = tree.filed.get(&place) {
        bail!(
            "issue {place} of the plan of {} was already filed as #{} by another `paja init \
             --connect`; close #{number}, the second copy, on GitHub",
            plan.name,
            earlier.number
        );
    }
    let filed = Filed {
        interview: plan.interview,
        issue: place,
        number,
        url: url.to_string(),
    };
    home.events()
        .append(&lock, EV_FILED, serde_json::to_value(&filed)?)?;
    Ok(())
}

fn filed_of(tree: &Tree) -> BTreeMap<usize, (u64, String)> {
    tree.filed
        .iter()
        .map(|(place, f)| (*place, (f.number, f.url.clone())))
        .collect()
}

/// Whether `a` and `b` are the same folder, however each is spelled.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
