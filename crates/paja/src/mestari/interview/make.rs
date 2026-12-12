//! After the plan (`paja project make`): the person sends it back with a note, and Mestari
//! revises it, or the project is made from it. What a project is made from is a [`Ready`]: the
//! plan's Markdown and summary redacted, the spec as it was read. Writing the project is
//! `init`'s; [`made`] records `interview.made` once it is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::plan::{ItemKind, ItemRef, Milestone, Place, Plan};
use super::tree::{next, By, Made, Next, Tree, EV_MADE};
use super::write::plan_step;
use super::{after_a_stop, load, prompt, record, show, Interview};
use crate::home::Home;
use crate::mestari::triage::as_data;
use crate::redact::{public_places, redact, user_homes};

/// The longest note on a plan, in characters.
const MAX_NOTE_CHARS: usize = 4_000;

/// A planned project, ready to be made.
#[derive(Debug, Clone)]
pub struct Ready {
    pub name: String,
    /// The project's folder, absolute.
    pub dir: PathBuf,
    /// The plan's stacks as Mestari named them; `init` makes each a usable stack name.
    pub stacks: Vec<String>,
    /// The plan's summary, redacted.
    pub summary: String,
    /// The plan as Markdown ([`plan_markdown`]), redacted.
    pub plan: String,
    /// The person's spec file as it was read when the interview started, unchanged.
    pub spec: Option<String>,
    /// What the plan says the code is built with ([`build_text`]), redacted.
    build: String,
    tree: Tree,
}

impl Ready {
    /// The summary as a prompt holds it: inert data on one line.
    pub fn brief(&self) -> String {
        as_data(&self.summary, true)
    }

    /// What the plan says the code is built with, as a prompt holds it: inert data. Its
    /// technologies, with the versions they name, and its decisions, which name the modules.
    pub fn build(&self) -> String {
        as_data(&self.build, false)
    }
}

/// The part of `plan` a skeleton is built from: its stacks, its technologies and its decisions,
/// one line each, so the toolchain versions and the modules' names it gives reach `init`.
fn build_text(plan: &Plan) -> String {
    let mut text = String::new();
    for (head, items) in [
        ("Stacks", &plan.stacks),
        ("Technologies", &plan.technologies),
    ] {
        text.push_str(&format!("{head}:\n"));
        for item in items {
            text.push_str(&format!("- {}\n", one_line(item)));
        }
    }
    text.push_str("Decisions:\n");
    for d in &plan.decisions {
        text.push_str(&format!(
            "- {}: {}\n",
            one_line(&d.title),
            one_line(&d.answer)
        ));
    }
    text
}

/// Interview `name`'s project, ready to be made: refused before the plan is written, after the
/// project was made, and when the plan names no stack, each naming what to do instead.
pub fn ready(home: &Home, name: &str) -> Result<Ready> {
    let tree = load(home, name)?;
    let plan = plan_of(&tree)?;
    if plan.stacks.is_empty() {
        bail!(
            "the plan of {name} names no stack to build it with; revise it with `paja project \
             make {name} --note \"<the language or framework to use>\"`"
        );
    }
    let dir = PathBuf::from(&tree.started.dir);
    let public = public(home, &dir);
    Ok(Ready {
        name: name.to_string(),
        stacks: plan.stacks.clone(),
        summary: public.redact(&plan.summary),
        plan: public.redact(&plan_markdown(name, plan)),
        build: public.redact(&build_text(plan)),
        spec: tree.started.spec.as_ref().map(|s| s.text.clone()),
        dir,
        tree,
    })
}

/// Record that `ready`'s project was made: `interview.made`, refused when the interview went on
/// since it was read.
pub fn made(home: &Home, ready: &Ready) -> Result<Interview> {
    let made = Made {
        interview: ready.tree.id,
    };
    record(home, &ready.tree, EV_MADE, &made)?;
    show(home, Some(&ready.name))
}

/// Send interview `name`'s plan back to Mestari with the person's `note`: Mestari writes it again
/// as the note asks, recorded as `interview.planned` with the note; nothing is made.
pub fn revise(home: &Home, name: &str, note: &str) -> Result<Interview> {
    let note = note.trim();
    if note.is_empty() {
        bail!(
            "the note is empty; say what to change in the plan, or leave --note out to make the \
             project as planned"
        );
    }
    if note.chars().count() > MAX_NOTE_CHARS {
        bail!("the note is longer than {MAX_NOTE_CHARS} characters; say what to change in fewer words");
    }
    let mut tree = load(home, name)?;
    let plan = plan_of(&tree)?.clone();
    tree.notes.push(note.to_string());
    plan_step(
        home,
        &tree,
        &prompt::revise_prompt(&tree, &plan),
        Some(note),
    )?;
    show(home, Some(name))
}

/// The plan of `tree`, while it is written and its project not made yet.
fn plan_of(tree: &Tree) -> Result<&Plan> {
    let name = &tree.started.name;
    if tree.made {
        bail!(
            "the project {name} was already made in {}; connect it to GitHub with `paja init \
             --connect <owner>/{name}` in that folder, and file what to change as issues",
            tree.started.dir
        );
    }
    match (&tree.plan, next(tree)) {
        (Some(plan), _) => Ok(plan),
        (None, Next::Ask(round)) => bail!(
            "interview {name} has no plan yet: round {} waits for your answers; answer it with \
             `paja project answer {name} --answers <file.json>`",
            round.number
        ),
        (None, _) => bail!(
            "interview {name} has no plan yet: its last step stopped; {}",
            after_a_stop(name)
        ),
    }
}

/// The plan of project `name` as `docs/plan.md` holds it: the summary, who uses it, the first
/// version's user stories, what is out of scope, the technologies, and each decision with who
/// made it and why.
pub fn plan_markdown(name: &str, plan: &Plan) -> String {
    let mut text = format!(
        "# {name}: the plan\n\n{}\n\n## Who uses it\n\n{}\n\n## User stories for the first \
         version\n\n",
        plan.summary.trim(),
        plan.users.trim()
    );
    bullets(&mut text, &plan.stories);
    text.push_str("## Out of scope\n\n");
    bullets(&mut text, &plan.out_of_scope);
    text.push_str("## Technologies\n\n");
    bullets(&mut text, &plan.technologies);
    text.push_str(
        "## Decisions\n\nEach with who made it (you, the person who asked for the project; your \
         spec; or Mestari, Paja's planner) and why.\n\n",
    );
    for d in &plan.decisions {
        let by = match d.by {
            By::Person => "you",
            By::Spec => "your spec",
            By::Mestari => "Mestari",
        };
        text.push_str(&format!(
            "- **{}**: {} (by {by}). {}\n",
            one_line(&d.title),
            one_line(&d.answer),
            one_line(&d.why)
        ));
    }
    text.push('\n');
    text.push_str(&coverage_markdown(plan));
    text.push_str(&milestones_markdown(&plan.milestones, &BTreeMap::new()));
    text
}

/// `docs/plan.md`'s Spec coverage section: a table of where the plan puts each part of the
/// person's spec, then the parts it gives no place, if any. Nothing without a spec.
fn coverage_markdown(plan: &Plan) -> String {
    if plan.coverage.is_empty() && plan.not_covered.is_empty() {
        return String::new();
    }
    let mut text = "## Spec coverage\n\nWhere the plan puts each part of your spec: the item that \
         builds it, out of scope, or not built and why.\n\n| Part | Where |\n| --- | --- |\n"
        .to_string();
    for c in &plan.coverage {
        let place = match &c.place {
            Place::Item(at) => match plan.item(*at) {
                Some(item) => format!("{at} {}", one_line(&item.title)),
                None => at.to_string(),
            },
            place => one_line(&place.to_string()),
        };
        text.push_str(&format!("| {} | {} |\n", cell(&c.part), cell(&place)));
    }
    text.push('\n');
    if !plan.not_covered.is_empty() {
        text.push_str(
            "### Not covered\n\nThe plan gives these parts of your spec no place; send it back \
             with a note to place them.\n\n",
        );
        bullets(&mut text, &plan.not_covered);
    }
    text
}

/// `text` as one cell of a Markdown table: on one line, its pipes escaped.
fn cell(text: &str) -> String {
    one_line(text).replace('|', "\\|")
}

/// The heading of `docs/plan.md`'s Milestones section.
const MILESTONES_HEADING: &str = "## Milestones";

/// `docs/plan.md`'s Milestones section: every milestone with its goal and its items, each filed
/// item with its issue number from `filed`, and the person's items marked as theirs. Only the
/// first is filed when the project is connected; each next one once the one before it is done.
pub fn milestones_markdown(
    milestones: &[Milestone],
    filed: &BTreeMap<ItemRef, (u64, String)>,
) -> String {
    let mut text = format!(
        "{MILESTONES_HEADING}\n\nBuilt in this order. Paja files a milestone's items as issues \
         once every issue of the milestone before it is closed.\n"
    );
    let theirs = milestones
        .iter()
        .flat_map(|m| &m.items)
        .any(|item| item.kind == ItemKind::Person);
    if theirs {
        text.push_str(
            "\nAn item marked *for you* is a step only you can take; Paja files it with no \
             label, and the items that depend on it wait until you close it.\n",
        );
    }
    for (m, milestone) in (1..).zip(milestones) {
        text.push_str(&format!(
            "\n### {m}. {}\n\n{}\n\n",
            one_line(&milestone.title),
            one_line(&milestone.goal)
        ));
        for (i, item) in (1..).zip(&milestone.items) {
            let number = filed
                .get(&ItemRef {
                    milestone: m,
                    item: i,
                })
                .map(|(n, _)| format!(" (#{n})"))
                .unwrap_or_default();
            let mark = match item.kind {
                ItemKind::Build => "",
                ItemKind::Person => " *for you*",
            };
            text.push_str(&format!("{i}. {}{mark}{number}\n", one_line(&item.title)));
        }
    }
    text
}

/// `items` as a Markdown list, or `None.`, then a blank line.
fn bullets(text: &mut String, items: &[String]) {
    if items.is_empty() {
        text.push_str("None.\n");
    }
    for item in items {
        text.push_str(&format!("- {}\n", one_line(item)));
    }
    text.push('\n');
}

/// `text` on one line, so it stays one list item.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a plan's text is redacted against before it leaves the machine: the factory home, the
/// project's folder and the user's home folders.
pub(super) struct Public {
    factory_home: PathBuf,
    dir: PathBuf,
    homes: Vec<PathBuf>,
}

/// The places a plan of the project in `dir` names instead of showing.
pub(super) fn public(home: &Home, dir: &Path) -> Public {
    Public {
        factory_home: home.root().to_path_buf(),
        dir: dir.to_path_buf(),
        homes: user_homes(),
    }
}

impl Public {
    /// `text` with tokens and those places redacted.
    pub(super) fn redact(&self, text: &str) -> String {
        redact(
            text,
            &public_places(&self.factory_home, &self.dir, &self.homes),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{milestones_markdown, plan_markdown};
    use crate::mestari::interview::plan::{
        Covered, ItemKind, ItemRef, Milestone, Place, Plan, PlannedIssue,
    };

    #[test]
    fn the_plan_lists_where_each_part_of_the_spec_is_and_what_is_not_covered() {
        let plan = |coverage: Vec<Covered>, not_covered: Vec<String>| Plan {
            summary: "S".into(),
            users: "U".into(),
            stories: vec![],
            out_of_scope: vec!["Trading".into()],
            decisions: vec![],
            stacks: vec!["rust".into()],
            technologies: vec![],
            rules: vec![],
            milestones: milestones(),
            coverage,
            not_covered,
        };
        let covered = |part: &str, place: Place| Covered {
            part: part.into(),
            place,
        };
        let coverage = vec![
            covered("Phases", Place::Item("1.2".parse().unwrap())),
            covered("A | B", Place::OutOfScope),
            covered("Pitch", Place::NotBuilt("a pitch".into())),
        ];
        let text = plan_markdown("house", &plan(coverage.clone(), vec![]));
        assert!(
            text.contains(
                "## Spec coverage\n\nWhere the plan puts each part of your spec: the item that \
                 builds it, out of scope, or not built and why.\n\n| Part | Where |\n| --- | --- |\n\
                 | Phases | 1.2 Add a book |\n| A \\| B | out of scope |\n\
                 | Pitch | not built: a pitch |\n\n## Milestones"
            ),
            "{text}"
        );
        assert!(!text.contains("Not covered"), "{text}");
        let text = plan_markdown("house", &plan(coverage, vec!["Weather shell".into()]));
        assert!(
            text.contains("### Not covered\n\n") && text.contains("- Weather shell\n"),
            "{text}"
        );
        // Without a spec there is no section.
        let text = plan_markdown("house", &plan(vec![], vec![]));
        assert!(!text.contains("Spec coverage"), "{text}");
    }

    fn milestones() -> Vec<Milestone> {
        let item = |title: &str| PlannedIssue {
            title: title.into(),
            build: "B".into(),
            done_when: vec![],
            spec: vec![],
            depends_on: vec![],
            kind: ItemKind::Build,
        };
        vec![
            Milestone {
                title: "One list".into(),
                goal: "Books can be added.".into(),
                items: vec![item("Skeleton"), item("Add a\nbook")],
            },
            Milestone {
                title: "Sharing".into(),
                goal: "Lists are shared.".into(),
                items: vec![
                    item("Share"),
                    PlannedIssue {
                        kind: ItemKind::Person,
                        ..item("Choose a host")
                    },
                ],
            },
        ]
    }

    #[test]
    fn the_milestones_section_lists_every_item_with_the_number_of_each_filed_one() {
        let filed = BTreeMap::from([
            (
                ItemRef {
                    milestone: 1,
                    item: 1,
                },
                (11, "u".to_string()),
            ),
            (
                ItemRef {
                    milestone: 1,
                    item: 2,
                },
                (12, "u".to_string()),
            ),
        ]);
        let text = milestones_markdown(&milestones(), &filed);
        assert!(text.starts_with("## Milestones\n\n"), "{text}");
        assert!(
            text.contains(
                "### 1. One list\n\nBooks can be added.\n\n1. Skeleton (#11)\n2. Add a book (#12)\n\n\
                 ### 2. Sharing\n\nLists are shared.\n\n1. Share\n2. Choose a host *for you*\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("An item marked *for you* is a step only you can take"),
            "{text}"
        );
    }
}
