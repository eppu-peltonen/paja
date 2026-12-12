//! After the project is made and connected (`paja init --connect`): the plan's milestones,
//! redacted, as they are filed, and `interview.filed` for each item filed, so a second try files
//! only what is missing. `init` files the first milestone on connect; a run files the next one
//! with [`file_next_milestone`] once the current one's issues are all closed. Until it is
//! connected, a made project is [`unconnected`], so Paja Desk can list it and offer to connect it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde::Serialize;

use super::make::{milestones_markdown, public};
use super::milestones::{file, step, FiledIssue, Step};
use super::plan::{ItemRef, Milestone, PlannedIssue};
use super::tree::{Connected, Filed, Tree, EV_CONNECTED, EV_FILED};
use crate::forge::{Forge, IssueState};
use crate::home::Home;

/// The plan of a made project, its milestones as they are filed.
#[derive(Debug, Clone)]
pub struct PlanIssues {
    /// The interview's name.
    pub name: String,
    /// The plan's milestones in build order, their items' titles and bodies redacted.
    pub milestones: Vec<Milestone>,
    /// The items filed already: the issue's number and URL.
    pub filed: BTreeMap<ItemRef, (u64, String)>,
    interview: u64,
}

impl PlanIssues {
    fn of(home: &Home, tree: &Tree) -> Option<Self> {
        let plan = tree.plan.as_ref().filter(|_| tree.made)?;
        let public = public(home, Path::new(&tree.started.dir));
        let redact = |issue: &PlannedIssue| PlannedIssue {
            title: public.redact(&issue.title),
            body: public.redact(&issue.body),
            depends_on: issue.depends_on.clone(),
        };
        let milestones = plan
            .milestones
            .iter()
            .map(|m| Milestone {
                title: public.redact(&m.title),
                goal: public.redact(&m.goal),
                items: m.items.iter().map(redact).collect(),
            })
            .collect();
        Some(PlanIssues {
            name: tree.started.name.clone(),
            milestones,
            filed: filed_of(tree),
            interview: tree.id,
        })
    }

    /// File the items of milestone `number` still missing on `forge`, with the work label `work`,
    /// recording each; every item of that milestone, in order.
    pub fn file(
        &self,
        home: &Home,
        forge: &impl Forge,
        work: &str,
        number: usize,
    ) -> Result<Vec<FiledIssue>> {
        let record = |place, n, url: &str| filed(home, self, place, n, url);
        file(forge, work, &self.milestones, number, &self.filed, record)
    }
}

/// The plan of the project made in `dir` from an interview, once it is made; None when no
/// interview made a project there.
pub fn of_project(home: &Home, dir: &Path) -> Result<Option<PlanIssues>> {
    let events = home.events().read_all()?;
    let tree = Tree::in_dir(&events, |started| {
        crate::jono::same_dir(Path::new(started), dir)
    });
    Ok(tree.and_then(|tree| PlanIssues::of(home, &tree)))
}

/// A milestone a run filed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NextMilestone {
    /// The interview's name, the project's.
    pub project: String,
    /// The milestone's place in the plan, from 1.
    pub milestone: usize,
    pub issues: Vec<FiledIssue>,
    /// `docs/plan.md`'s Milestones section, every filed item's number beside it.
    pub section: String,
}

/// When the project an interview made and connected to `repo` (`owner/name`) has a milestone
/// due, file it on `forge` with the work label `work`: the next one once every filed issue of
/// the current one is closed, or the rest of one a failure left half filed. None when nothing
/// is due, or no interview made `repo`.
pub fn file_next_milestone(
    home: &Home,
    forge: &impl Forge,
    repo: &str,
    work: &str,
) -> Result<Option<NextMilestone>> {
    let events = home.events().read_all()?;
    let Some(plan) = Tree::all(&events)
        .iter()
        .rev()
        .filter(|tree| {
            tree.connected
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case(repo))
        })
        .find_map(|tree| PlanIssues::of(home, tree))
    else {
        return Ok(None);
    };
    let numbers = plan.filed.iter().map(|(at, (n, _))| (*at, *n)).collect();
    let number = match step(&plan.milestones, &numbers) {
        Step::NotConnected | Step::Done => return Ok(None),
        Step::Finish(number) => number,
        Step::WhenClosed { open, next } => {
            for issue in open {
                if forge.state(issue)? != IssueState::Closed {
                    return Ok(None);
                }
            }
            next
        }
    };
    crate::mestari::progress(&format!(
        "milestone {} of {}'s plan is due: filing its items on {repo}",
        number, plan.name
    ));
    let issues = plan.file(home, forge, work, number)?;
    let filed = of_project_tree(home, plan.interview)?
        .map(|now| now.filed)
        .unwrap_or_default();
    Ok(Some(NextMilestone {
        project: plan.name.clone(),
        milestone: number,
        issues,
        section: milestones_markdown(&plan.milestones, &filed),
    }))
}

/// The plan of interview `id`, as the log has it now.
fn of_project_tree(home: &Home, id: u64) -> Result<Option<PlanIssues>> {
    let events = home.events().read_all()?;
    Ok(Tree::all(&events)
        .into_iter()
        .find(|tree| tree.id == id)
        .and_then(|tree| PlanIssues::of(home, &tree)))
}

/// A project an interview made that isn't one of Paja's repositories yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unconnected {
    /// The interview's name, the project's.
    pub name: String,
    /// The project's folder.
    pub dir: String,
    /// The GitHub repository (`owner/name`) it was connected to, every issue of its plan filed,
    /// when it was but wasn't added to Paja's repositories after; null before it is connected.
    pub connected: Option<String>,
}

/// The projects interviews made whose folder still exists and that no sync recorded a checkout
/// in, newest first: made locally and not yet added to Paja's repositories, most of them not
/// connected to GitHub yet either (`paja init --connect`, Paja Desk's Repositories' Add, which
/// adds it too). Each interview once, also one whose name a later interview took.
pub fn unconnected(home: &Home) -> Result<Vec<Unconnected>> {
    let events = home.events().read_all()?;
    Ok(Tree::all(&events)
        .into_iter()
        .rev()
        .filter(|tree| tree.made)
        .filter(|tree| {
            let dir = Path::new(&tree.started.dir);
            dir.is_dir() && !crate::jono::checked_out_in(&events, dir)
        })
        .map(|tree| Unconnected {
            name: tree.started.name,
            dir: tree.started.dir,
            connected: tree.connected,
        })
        .collect())
}

/// Record that the plan's item `place` was filed as `number` at `url`: `interview.filed`, refused
/// when another connect or run recorded it meanwhile.
pub fn filed(home: &Home, plan: &PlanIssues, place: ItemRef, number: u64, url: &str) -> Result<()> {
    let lock = home.lock()?;
    let events = home.events().read_all()?;
    let tree = Tree::all(&events)
        .into_iter()
        .find(|tree| tree.id == plan.interview)
        .ok_or_else(|| anyhow!("the interview {} is no longer in the event log", plan.name))?;
    if let Some(earlier) = tree.filed.get(&place) {
        bail!(
            "item {place} of the plan of {} was already filed as #{} by another `paja init \
             --connect` or `paja run`; close #{number}, the second copy, on GitHub",
            plan.name,
            earlier.number
        );
    }
    let filed = Filed {
        interview: plan.interview,
        milestone: place.milestone,
        issue: place.item,
        number,
        url: url.to_string(),
    };
    home.events()
        .append(&lock, EV_FILED, serde_json::to_value(&filed)?)?;
    Ok(())
}

/// Record that the made project of `plan` is connected to `repo` with every one of its issues
/// filed: `interview.connected`, once.
pub fn connected(home: &Home, plan: &PlanIssues, repo: &str) -> Result<()> {
    let lock = home.lock()?;
    let events = home.events().read_all()?;
    let tree = Tree::all(&events)
        .into_iter()
        .find(|tree| tree.id == plan.interview);
    if tree.is_none_or(|tree| tree.connected.is_some()) {
        return Ok(());
    }
    let connected = Connected {
        interview: plan.interview,
        repo: repo.to_string(),
    };
    home.events()
        .append(&lock, EV_CONNECTED, serde_json::to_value(&connected)?)?;
    Ok(())
}

fn filed_of(tree: &Tree) -> BTreeMap<ItemRef, (u64, String)> {
    tree.filed
        .iter()
        .map(|(place, f)| (*place, (f.number, f.url.clone())))
        .collect()
}
