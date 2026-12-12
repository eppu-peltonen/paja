//! After the project is made and connected (`paja init --connect`): the plan's milestones,
//! redacted, as they are filed, and `interview.filed` for each item filed, so a second try files
//! only what is missing. `init` files the first milestone on connect; a run files the next one
//! with [`file_next_milestone`] once the current one's issues are all closed. Until it is
//! connected, a made project is [`unconnected`], so Paja Desk can list it and offer to connect it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

use super::make::{milestones_markdown, public};
use super::milestones::{file, plan_update, step, FiledIssue, Filing, Step};
use super::plan::{ItemRef, Milestone, PlannedIssue};
use super::spec_links::Headings;
use super::tree::{Connected, Filed, PlanFiled, Tree, EV_CONNECTED, EV_FILED, EV_PLAN_FILED};
use crate::forge::{issue_number, Forge, IssueState};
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
    /// The plan's rules that always hold, redacted.
    rules: Vec<String>,
    /// The headings of the spec the interview started from.
    spec: Headings,
    /// The milestones whose plan update is filed.
    documented: BTreeSet<usize>,
    interview: u64,
}

impl PlanIssues {
    fn of(home: &Home, tree: &Tree) -> Option<Self> {
        let plan = tree.plan.as_ref().filter(|_| tree.made)?;
        let public = public(home, Path::new(&tree.started.dir));
        let redact = |issue: &PlannedIssue| PlannedIssue {
            title: public.redact(&issue.title),
            build: public.redact(&issue.build),
            done_when: issue.done_when.iter().map(|l| public.redact(l)).collect(),
            spec: issue.spec.clone(),
            depends_on: issue.depends_on.clone(),
            kind: issue.kind,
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
            rules: plan.rules.iter().map(|r| public.redact(r)).collect(),
            spec: Headings::of(tree.started.spec.as_ref().map(|s| s.text.as_str())),
            documented: tree.plan_filed.keys().copied().collect(),
            interview: tree.id,
        })
    }

    /// File the items of milestone `number` still missing on `forge`, the repository `repo`
    /// (`owner/name`), with the work label `work`, recording each; every item of that milestone,
    /// in order.
    pub fn file(
        &self,
        home: &Home,
        forge: &impl Forge,
        repo: &str,
        work: &str,
        number: usize,
    ) -> Result<Vec<FiledIssue>> {
        let record = |place, n, url: &str| filed(home, self, place, n, url);
        let plan = Filing {
            milestones: &self.milestones,
            rules: &self.rules,
            spec: &self.spec,
            repo,
        };
        file(forge, work, &plan, number, &self.filed, record)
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
    /// The work issue that records the milestone's numbers in `docs/plan.md`.
    pub plan_update: FiledIssue,
}

/// When the project an interview made and connected to `repo` (`owner/name`) has a milestone
/// due, file it on `forge` with the work label `work`: the next one once every filed issue of
/// the current one is closed, or the rest of one a failure left half filed. Its items, then the
/// work issue that brings `docs/plan.md`'s Milestones section up to date, each recorded once
/// filed, so a run after a failure files only what is missing. None when nothing is due, or no
/// interview made `repo`.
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
    let number = match step(&plan.milestones, &numbers, &plan.documented) {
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
    let issues = plan.file(home, forge, repo, work, number)?;
    let plan_update = plan.file_plan_update(home, forge, work, number)?;
    Ok(Some(NextMilestone {
        project: plan.name.clone(),
        milestone: number,
        issues,
        plan_update,
    }))
}

impl PlanIssues {
    /// Whether the plan update of milestone `number` is filed.
    pub fn documented(&self, number: usize) -> bool {
        self.documented.contains(&number)
    }

    /// The work issue that records milestone `number`'s issue numbers in `docs/plan.md`, once
    /// every item of it is filed: the one filed before, or filed now on `forge` with the work
    /// label `work`, built from the log as it is now and recorded as `interview.plan_filed`.
    pub fn file_plan_update(
        &self,
        home: &Home,
        forge: &impl Forge,
        work: &str,
        number: usize,
    ) -> Result<FiledIssue> {
        let now = of_interview(home, self.interview)?;
        match now.plan_filed.get(&number) {
            Some(earlier) => Ok(FiledIssue {
                number: earlier.number,
                title: plan_update(number, "").0,
                url: earlier.url.clone(),
            }),
            None => file_plan_update(home, forge, work, self, &now, number),
        }
    }
}

/// File the work issue that records milestone `number`'s issue numbers, as `now` has them, in
/// `docs/plan.md`, and record it: `interview.plan_filed`, refused when another run recorded it
/// meanwhile.
fn file_plan_update(
    home: &Home,
    forge: &impl Forge,
    work: &str,
    plan: &PlanIssues,
    now: &Tree,
    number: usize,
) -> Result<FiledIssue> {
    let section = milestones_markdown(&plan.milestones, &filed_of(now));
    let (title, body) = plan_update(number, &section);
    let url = forge.open_issue(Some(work), &title, &body)?;
    let filed = issue_number(&url).ok_or_else(|| {
        anyhow!("GitHub answered {url:?} for the plan update of milestone {number}, which names no issue")
    })?;
    let lock = home.lock()?;
    let again = Tree::all(&home.events().read_all()?)
        .into_iter()
        .find(|tree| tree.id == plan.interview);
    if let Some(earlier) = again.and_then(|tree| tree.plan_filed.get(&number).cloned()) {
        bail!(
            "the plan update of milestone {number} of {} was already filed as #{} by another \
             `paja run` or `paja init --connect`; close #{filed}, the second copy, on GitHub",
            plan.name,
            earlier.number
        );
    }
    let recorded = PlanFiled {
        interview: plan.interview,
        milestone: number,
        number: filed,
        url: url.clone(),
    };
    home.events()
        .append(&lock, EV_PLAN_FILED, serde_json::to_value(&recorded)?)
        .with_context(|| {
            format!("the plan update of milestone {number} was filed as #{filed} but not recorded")
        })?;
    Ok(FiledIssue {
        number: filed,
        title,
        url,
    })
}

/// Interview `id`, as the log has it now.
fn of_interview(home: &Home, id: u64) -> Result<Tree> {
    let events = home.events().read_all()?;
    Tree::all(&events)
        .into_iter()
        .find(|tree| tree.id == id)
        .ok_or_else(|| anyhow!("interview {id} is no longer in the event log"))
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::file_next_milestone;
    use crate::forge::fake::FakeForge;
    use crate::home::Home;
    use crate::mestari::interview::tree::{
        EV_CONNECTED, EV_FILED, EV_MADE, EV_PLANNED, EV_STARTED,
    };

    /// A home whose log has project `books` made from a plan of two milestones of two items each
    /// and connected to `acme/books`, with milestone 1 filed as #1 and #2, open on `forge`.
    fn connected(dir: &std::path::Path, forge: &FakeForge) -> Home {
        let home = Home::at(dir.join("home")).unwrap();
        let item = |title: &str, body: &str, on: &[&str]| json!({"title": title, "body": body, "depends_on": on});
        let plan = json!({
            "summary": "A reading list.", "users": "Readers", "stories": [], "out_of_scope": [],
            "decisions": [], "stacks": ["rust"], "milestones": [
                {"title": "One list", "goal": "Books.", "items": [
                    item("Skeleton", "Set it up.", &[]), item("Add a book", "Add one.", &["1.1"])
                ]},
                {"title": "Sharing", "goal": "Shared.", "items": [
                    item("Share a list", "Share it.", &["1.2"]),
                    item("Revoke a share", "Revoke it.", &["2.1"])
                ]}
            ]
        });
        let events = [
            (
                EV_STARTED,
                json!({"name": "books", "dir": dir.join("books"), "about": "books", "spec": null, "prefer": []}),
            ),
            (
                EV_PLANNED,
                json!({"interview": 1, "plan": plan, "step": null}),
            ),
            (EV_MADE, json!({"interview": 1})),
            (
                EV_FILED,
                json!({"interview": 1, "milestone": 1, "issue": 1, "number": 1, "url": "u1"}),
            ),
            (
                EV_FILED,
                json!({"interview": 1, "milestone": 1, "issue": 2, "number": 2, "url": "u2"}),
            ),
            (EV_CONNECTED, json!({"interview": 1, "repo": "acme/books"})),
        ];
        let lock = home.lock().unwrap();
        for (kind, data) in events {
            home.events().append(&lock, kind, data).unwrap();
        }
        drop(lock);
        forge.put(1, "", &["factory"]);
        forge.put(2, "", &["factory"]);
        home
    }

    fn close(forge: &FakeForge, numbers: &[u64]) {
        for n in numbers {
            forge.0.borrow_mut().issues.get_mut(n).unwrap().open = false;
        }
    }

    #[test]
    fn the_next_milestone_is_filed_once_the_current_ones_issues_are_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let forge = FakeForge::default();
        let home = connected(tmp.path(), &forge);
        let next = || file_next_milestone(&home, &forge, "acme/books", "factory").unwrap();
        // #2 is still open: nothing is filed.
        close(&forge, &[1]);
        assert!(next().is_none());
        assert_eq!(forge.0.borrow().issues.len(), 2);

        close(&forge, &[2]);
        let filed = next().unwrap();
        assert_eq!(filed.milestone, 2);
        let numbers: Vec<u64> = filed.issues.iter().map(|i| i.number).collect();
        assert_eq!(numbers, [3, 4]);
        assert_eq!(filed.plan_update.number, 5);
        {
            let state = forge.0.borrow();
            assert_eq!(
                state.issues[&3].body,
                "## Build\n\nShare it.\n\nDepends on #2"
            );
            assert_eq!(
                state.issues[&4].body,
                "## Build\n\nRevoke it.\n\nDepends on #3"
            );
            let update = &state.issues[&5];
            assert_eq!(
                update.title,
                "Plan: record milestone 2's issues in docs/plan.md"
            );
            assert!(
                update
                    .body
                    .contains("1. Skeleton (#1)\n2. Add a book (#2)\n"),
                "{}",
                update.body
            );
            assert!(
                update
                    .body
                    .contains("1. Share a list (#3)\n2. Revoke a share (#4)\n"),
                "{}",
                update.body
            );
            for n in 3..=5 {
                assert!(state.issues[&n].labels.contains("factory"), "#{n}");
            }
        }
        // Every milestone is filed: a later run files nothing, also once they are closed.
        close(&forge, &[3, 4, 5]);
        assert!(next().is_none());
        assert_eq!(forge.0.borrow().issues.len(), 5);
    }

    #[test]
    fn the_first_milestones_plan_update_is_filed_once_with_its_numbers() {
        let tmp = tempfile::tempdir().unwrap();
        let forge = FakeForge::default();
        let home = connected(tmp.path(), &forge);
        let plan = || {
            super::of_project(&home, &tmp.path().join("books"))
                .unwrap()
                .unwrap()
        };
        assert!(!plan().documented(1));
        let update = plan()
            .file_plan_update(&home, &forge, "factory", 1)
            .unwrap();
        assert_eq!(update.number, 3);
        {
            let state = forge.0.borrow();
            let filed = &state.issues[&3];
            assert_eq!(
                filed.title,
                "Plan: record milestone 1's issues in docs/plan.md"
            );
            assert!(filed.labels.contains("factory"));
            assert!(
                filed
                    .body
                    .contains("1. Skeleton (#1)\n2. Add a book (#2)\n\n### 2. Sharing"),
                "{}",
                filed.body
            );
        }
        // Recorded: a second connect gets the same issue and files nothing more.
        assert!(plan().documented(1));
        let again = plan()
            .file_plan_update(&home, &forge, "factory", 1)
            .unwrap();
        assert_eq!((again.number, again.url), (3, update.url));
        assert_eq!(forge.0.borrow().issues.len(), 3);
    }

    #[test]
    fn a_plan_update_a_failure_left_out_is_filed_by_the_next_run_and_no_item_twice() {
        let tmp = tempfile::tempdir().unwrap();
        let forge = FakeForge::default();
        let home = connected(tmp.path(), &forge);
        close(&forge, &[1, 2]);
        forge.fail("open_issue");
        let err = file_next_milestone(&home, &forge, "acme/books", "factory").unwrap_err();
        assert!(format!("{err:#}").contains("open_issue"), "{err:#}");

        // As a failure of the plan update leaves it: the items filed and recorded, no update.
        forge.0.borrow_mut().failing.clear();
        forge.put(3, "", &["factory"]);
        forge.put(4, "", &["factory"]);
        let lock = home.lock().unwrap();
        for (issue, number) in [(1, 3), (2, 4)] {
            let data = json!({"interview": 1, "milestone": 2, "issue": issue, "number": number, "url": "u"});
            home.events().append(&lock, EV_FILED, data).unwrap();
        }
        drop(lock);
        let filed = file_next_milestone(&home, &forge, "acme/books", "factory")
            .unwrap()
            .unwrap();
        let numbers: Vec<u64> = filed.issues.iter().map(|i| i.number).collect();
        assert_eq!((numbers, filed.plan_update.number), (vec![3, 4], 5));
        assert_eq!(forge.0.borrow().issues.len(), 5);
        assert!(file_next_milestone(&home, &forge, "acme/books", "factory")
            .unwrap()
            .is_none());
        assert_eq!(forge.0.borrow().issues.len(), 5);
    }
}
