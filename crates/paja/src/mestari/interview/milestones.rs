//! Filing the plan a milestone at a time: `paja init --connect` files the first milestone's
//! items, and once every filed issue of a milestone is closed, a run files the next one's. Each
//! item is filed in build order, a build item with the work label and a body in sections (what to
//! build, when it is done, the spec it implements and the plan's rules) and a person item with
//! none and the "For you" opening, with a `Depends on` line naming the real numbers of the items
//! it needs, and is recorded (`interview.filed`) before the next is filed, so a second try after
//! a failure files only what is missing and never one twice. Every milestone ends with one more
//! work issue, its [`plan_update`]: `docs/plan.md`'s Milestones section with the new numbers,
//! which lands like any docs change; `paja init --connect` files milestone 1's, a run each later
//! one's. [`step`] is the pure rule of what is due; the forge is the caller's.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;

use super::plan::{ItemKind, ItemRef, Milestone, PlannedIssue};
use super::spec_links::Headings;
use crate::forge::{issue_number, Forge};
use crate::jono::dependencies;

/// One of the plan's items on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FiledIssue {
    pub number: u64,
    pub title: String,
    pub url: String,
}

/// What filing the plan comes to next, from what is filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing is filed yet: `paja init --connect` files milestone 1.
    NotConnected,
    /// Milestone `.0` was begun and not finished (a filing failed): file the rest of it.
    Finish(usize),
    /// Every item of the current milestone is filed: once each issue in `open` is closed,
    /// milestone `next` is filed.
    WhenClosed { open: Vec<u64>, next: usize },
    /// Every milestone is filed.
    Done,
}

/// What is due for `milestones`, with `filed` the numbers of the items filed so far and
/// `documented` the milestones whose plan update ([`plan_update`]) is filed. A milestone after
/// the first is finished once its items and its plan update are filed. Milestone 1's plan update
/// is `paja init --connect`'s to file, and the next milestone doesn't wait for it, so a project
/// connected before plan updates existed, which has none for milestone 1, isn't given a new
/// issue or held up.
pub fn step(
    milestones: &[Milestone],
    filed: &BTreeMap<ItemRef, u64>,
    documented: &BTreeSet<usize>,
) -> Step {
    let Some(current) = filed.keys().map(|at| at.milestone).max() else {
        return Step::NotConnected;
    };
    let Some(milestone) = milestones.get(current - 1) else {
        return Step::Done;
    };
    let ours = |item| ItemRef {
        milestone: current,
        item,
    };
    if (1..=milestone.items.len()).any(|i| !filed.contains_key(&ours(i)))
        || (current > 1 && !documented.contains(&current))
    {
        return Step::Finish(current);
    }
    if current >= milestones.len() {
        return Step::Done;
    }
    Step::WhenClosed {
        open: (1..=milestone.items.len())
            .filter_map(|i| filed.get(&ours(i)).copied())
            .collect(),
        next: current + 1,
    }
}

/// What the plan's issues are filed from: its milestones, the rules every build item carries, and
/// the spec's headings, which link into the spec of `repo` (`owner/name`).
pub struct Filing<'a> {
    pub milestones: &'a [Milestone],
    pub rules: &'a [String],
    pub spec: &'a Headings,
    pub repo: &'a str,
}

/// File each item of milestone `number` of `plan` that `filed` (number and URL by item) lacks, in
/// order, with `label`; `record` keeps each one filed before the next is. Every item of that
/// milestone, in order.
pub fn file(
    forge: &impl Forge,
    label: &str,
    plan: &Filing,
    number: usize,
    filed: &BTreeMap<ItemRef, (u64, String)>,
    mut record: impl FnMut(ItemRef, u64, &str) -> Result<()>,
) -> Result<Vec<FiledIssue>> {
    let milestone = plan
        .milestones
        .get(number.wrapping_sub(1))
        .ok_or_else(|| anyhow!("the plan has no milestone {number}"))?;
    let mut numbers: BTreeMap<ItemRef, u64> = filed.iter().map(|(at, (n, _))| (*at, *n)).collect();
    let mut all = Vec::new();
    for (item, issue) in (1..).zip(&milestone.items) {
        let at = ItemRef {
            milestone: number,
            item,
        };
        let (number, url) = match filed.get(&at) {
            Some((number, url)) => (*number, url.clone()),
            None => {
                let body = body(issue, plan, &numbers)?;
                let label = match issue.kind {
                    ItemKind::Build => Some(label),
                    ItemKind::Person => None,
                };
                let url = forge.open_issue(label, &issue.title, &body)?;
                let number = issue_number(&url).ok_or_else(|| {
                    anyhow!("GitHub answered {url:?} for item {at}, which names no issue")
                })?;
                record(at, number, &url).with_context(|| {
                    format!("item {at} of the plan was filed as #{number} but not recorded")
                })?;
                (number, url)
            }
        };
        numbers.insert(at, number);
        all.push(FiledIssue {
            number,
            title: issue.title.clone(),
            url,
        });
    }
    Ok(all)
}

/// How a person item's body opens, so the person sees at once that the step is theirs.
const FOR_YOU: &str = "For you, not for Paja to build. Close this issue once it is done: \
     the items that depend on it wait until then.";

/// The body `issue` of `plan` is filed with. A build item's is its `## Build`, `## Done when` (a
/// line a check), `## Spec` (a link to each heading it implements) and `## Rules that always
/// hold` (the plan's rules); a person item's is the [`FOR_YOU`] opening and what is needed from
/// them, then its "Done when" and spec. A section with nothing in it is left out. Then a
/// `Depends on` line naming the issues it needs by the numbers in `numbers`, which every earlier
/// item has; any line of the plan's own Jono would read as a dependency is left out, since those
/// count by place in the plan.
fn body(issue: &PlannedIssue, plan: &Filing, numbers: &BTreeMap<ItemRef, u64>) -> Result<String> {
    let mut sections = Vec::new();
    let build = own(&issue.build);
    match issue.kind {
        ItemKind::Build if !build.is_empty() => sections.push(format!("## Build\n\n{build}")),
        ItemKind::Build => {}
        ItemKind::Person => sections.push(format!("{FOR_YOU}\n\n{build}").trim_end().to_string()),
    }
    let links: Vec<String> = issue
        .spec
        .iter()
        .map(|heading| plan.spec.link(plan.repo, heading))
        .collect();
    let rules = match issue.kind {
        ItemKind::Build => plan.rules,
        ItemKind::Person => &[],
    };
    for (heading, lines) in [
        ("## Done when", issue.done_when.as_slice()),
        ("## Spec", links.as_slice()),
        ("## Rules that always hold", rules),
    ] {
        let lines: Vec<String> = lines
            .iter()
            .map(|line| own(line))
            .filter(|line| !line.is_empty())
            .map(|line| format!("- {line}"))
            .collect();
        if !lines.is_empty() {
            sections.push(format!("{heading}\n\n{}", lines.join("\n")));
        }
    }
    let mut body = sections.join("\n\n");
    let needs = issue
        .depends_on
        .iter()
        .map(|at| {
            numbers.get(at).map(|n| format!("#{n}")).ok_or_else(|| {
                anyhow!(
                    "{:?} depends on item {at} of the plan, which has no number",
                    issue.title
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if !needs.is_empty() {
        body.push_str(&format!("\n\nDepends on {}", needs.join(", ")));
    }
    Ok(body.trim_start().to_string())
}

/// `text` less any line Jono would read as a dependency, trimmed.
fn own(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| dependencies(0, line).is_empty())
        .collect();
    lines.join("\n").trim().to_string()
}

/// The title and body of the work issue that brings `docs/plan.md` up to date once milestone
/// `number` is filed: its Milestones section, `section`, to write word for word. A docs change
/// like any other, which Mestari builds, reviews and lands. The section is fenced, so no line of
/// it reads as a dependency.
pub fn plan_update(number: usize, section: &str) -> (String, String) {
    let title = format!("Plan: record milestone {number}'s issues in docs/plan.md");
    let body = format!(
        "Milestone {number} of the plan is filed. Replace the `## Milestones` section of \
         `docs/plan.md` (from its heading up to the next `## ` heading, or the end of the file) \
         with the section below, word for word, so every filed item has its issue number beside \
         it; add the section at the end when the file has none. Change nothing else.\n\n\
         ````markdown\n{section}````\n"
    );
    (title, body)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{file, plan_update, step, FiledIssue, Filing, Step};
    use crate::forge::fake::FakeForge;
    use crate::mestari::interview::plan::{ItemKind, ItemRef, Milestone, PlannedIssue};
    use crate::mestari::interview::spec_links::Headings;

    static NO_SPEC: Headings = Headings::NONE;

    fn plain(milestones: &[Milestone]) -> Filing<'_> {
        Filing {
            milestones,
            rules: &[],
            spec: &NO_SPEC,
            repo: "acme/app",
        }
    }

    fn at(milestone: usize, item: usize) -> ItemRef {
        ItemRef { milestone, item }
    }

    fn planned(title: &str, body: &str, depends_on: &[ItemRef]) -> PlannedIssue {
        PlannedIssue {
            title: title.into(),
            build: body.into(),
            done_when: vec![],
            spec: vec![],
            depends_on: depends_on.to_vec(),
            kind: ItemKind::Build,
        }
    }

    #[test]
    fn a_person_item_is_filed_with_no_label_and_for_them_and_a_build_item_waits_on_it() {
        let forge = FakeForge::default();
        let choose = PlannedIssue {
            kind: ItemKind::Person,
            ..planned("Choose a store", "Which store, by milestone 2.", &[])
        };
        let milestone = Milestone {
            title: "M".into(),
            goal: "G".into(),
            items: vec![choose, planned("Leaderboard", "Post scores.", &[at(1, 1)])],
        };
        file(
            &forge,
            "factory",
            &plain(&[milestone]),
            1,
            &BTreeMap::new(),
            |_, _, _| Ok(()),
        )
        .unwrap();
        let state = forge.0.borrow();
        assert!(state.issues[&1].labels.is_empty());
        assert_eq!(
            state.issues[&1].body,
            "For you, not for Paja to build. Close this issue once it is done: the items that \
             depend on it wait until then.\n\nWhich store, by milestone 2."
        );
        assert!(state.issues[&2].labels.contains("factory"));
        assert_eq!(
            state.issues[&2].body,
            "## Build\n\nPost scores.\n\nDepends on #1"
        );
    }

    #[test]
    fn a_build_item_is_filed_in_sections_with_spec_links_and_the_rules_and_a_person_item_without_rules(
    ) {
        let forge = FakeForge::default();
        let spec = Headings::of(Some("# Solver\n\n## 10.4 Checks per member\n"));
        let rules = ["Port nothing; write the solver from the textbook method.".to_string()];
        let build = PlannedIssue {
            done_when: vec![
                "Beam A: deflection 12.5 mm ± 0.1 mm".into(),
                "Depends on #9".into(),
            ],
            spec: vec!["10.4 Checks per member".into()],
            ..planned(
                "Check members",
                "Check each member.\nDepends on #1",
                &[at(1, 1)],
            )
        };
        let person = PlannedIssue {
            kind: ItemKind::Person,
            spec: vec!["Solver".into()],
            ..planned("Choose a licence", "Which licence.", &[])
        };
        let milestones = [Milestone {
            title: "M".into(),
            goal: "G".into(),
            items: vec![person, build],
        }];
        let plan = Filing {
            milestones: &milestones,
            rules: &rules,
            spec: &spec,
            repo: "acme/solver",
        };
        file(&forge, "factory", &plan, 1, &BTreeMap::new(), |_, _, _| {
            Ok(())
        })
        .unwrap();
        let state = forge.0.borrow();
        assert_eq!(
            state.issues[&2].body,
            "## Build\n\nCheck each member.\n\n\
             ## Done when\n\n- Beam A: deflection 12.5 mm ± 0.1 mm\n\n\
             ## Spec\n\n- [10.4 Checks per member](https://github.com/acme/solver/blob/HEAD/docs/spec.md#104-checks-per-member)\n\n\
             ## Rules that always hold\n\n- Port nothing; write the solver from the textbook method.\n\n\
             Depends on #1"
        );
        let theirs = &state.issues[&1].body;
        assert!(
            theirs.starts_with("For you, not for Paja to build.")
                && theirs.ends_with("Which licence.\n\n## Spec\n\n- [Solver](https://github.com/acme/solver/blob/HEAD/docs/spec.md#solver)"),
            "{theirs}"
        );
    }

    fn two() -> Vec<Milestone> {
        let milestone = |items| Milestone {
            title: "M".into(),
            goal: "G".into(),
            items,
        };
        vec![
            milestone(vec![
                planned("One", "The smallest piece.", &[]),
                planned("Two", "Next.\nDepends on #1", &[at(1, 1)]),
                planned("Three", "More.", &[]),
                planned("Four", "Last.", &[at(1, 2), at(1, 3)]),
            ]),
            milestone(vec![
                planned("Five", "On.", &[at(1, 4)]),
                planned("Six", "On.", &[at(2, 1)]),
            ]),
        ]
    }

    #[test]
    fn a_milestone_is_filed_in_order_with_the_label_and_real_numbers() {
        let forge = FakeForge::default();
        // The repository has issues already, so plan places and numbers differ.
        forge.put(1, "", &[]);
        forge.put(2, "", &[]);
        let filed = file(
            &forge,
            "factory",
            &plain(&two()),
            1,
            &BTreeMap::new(),
            |_, _, _| Ok(()),
        )
        .unwrap();
        let numbers: Vec<u64> = filed.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [3, 4, 5, 6]);
        let state = forge.0.borrow();
        assert_eq!(state.issues[&3].title, "One");
        assert_eq!(state.issues[&3].body, "## Build\n\nThe smallest piece.");
        // The plan's own line, which counts by place, is replaced by the real one.
        assert_eq!(state.issues[&4].body, "## Build\n\nNext.\n\nDepends on #3");
        assert_eq!(
            state.issues[&6].body,
            "## Build\n\nLast.\n\nDepends on #4, #5"
        );
        assert!(state.issues[&6].labels.contains("factory"));
        // Milestone 2 is not filed with milestone 1.
        assert_eq!(state.issues.len(), 6);
    }

    #[test]
    fn the_next_milestone_names_the_numbers_of_the_earlier_ones() {
        let forge = FakeForge::default();
        let earlier: BTreeMap<ItemRef, (u64, String)> = (1..=4)
            .map(|i| (at(1, i), (10 + i as u64, format!("u{i}"))))
            .collect();
        let mut recorded = Vec::new();
        let filed = file(
            &forge,
            "factory",
            &plain(&two()),
            2,
            &earlier,
            |place, n, _| {
                recorded.push((place, n));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(recorded, [(at(2, 1), 1), (at(2, 2), 2)]);
        let state = forge.0.borrow();
        assert_eq!(state.issues[&1].body, "## Build\n\nOn.\n\nDepends on #14");
        assert_eq!(state.issues[&2].body, "## Build\n\nOn.\n\nDepends on #1");
        assert_eq!(filed.len(), 2);
    }

    #[test]
    fn a_second_run_after_a_failure_files_only_what_is_missing() {
        let forge = FakeForge::default();
        let mut kept = BTreeMap::new();
        let error = file(
            &forge,
            "factory",
            &plain(&two()),
            1,
            &BTreeMap::new(),
            |place, n, url: &str| {
                kept.insert(place, (n, url.to_string()));
                if place == at(1, 2) {
                    forge.fail("open_issue");
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("open_issue"), "{error}");
        assert_eq!(kept.len(), 2);
        let numbers = kept.iter().map(|(k, (n, _))| (*k, *n)).collect();
        assert_eq!(step(&two(), &numbers, &BTreeSet::new()), Step::Finish(1));

        forge.0.borrow_mut().failing.clear();
        let mut again = Vec::new();
        let filed = file(
            &forge,
            "factory",
            &plain(&two()),
            1,
            &kept,
            |place, _, _| {
                again.push(place);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(again, [at(1, 3), at(1, 4)]);
        let state = forge.0.borrow();
        assert_eq!(state.issues.len(), 4);
        assert_eq!(
            state.issues[&4].body,
            "## Build\n\nLast.\n\nDepends on #2, #3"
        );
        let titles: Vec<&str> = filed
            .iter()
            .map(|f: &FiledIssue| f.title.as_str())
            .collect();
        assert_eq!(titles, ["One", "Two", "Three", "Four"]);
    }

    #[test]
    fn the_next_milestone_waits_for_every_issue_of_the_current_one() {
        let plan = two();
        let none = BTreeSet::new();
        assert_eq!(step(&plan, &BTreeMap::new(), &none), Step::NotConnected);
        let first: BTreeMap<ItemRef, u64> = (1..=4).map(|i| (at(1, i), 10 + i as u64)).collect();
        // The next milestone doesn't wait for milestone 1's plan update, `init --connect`'s to file.
        assert_eq!(
            step(&plan, &first, &none),
            Step::WhenClosed {
                open: vec![11, 12, 13, 14],
                next: 2
            }
        );
        let mut both = first.clone();
        both.insert(at(2, 1), 20);
        assert_eq!(step(&plan, &both, &none), Step::Finish(2));
        both.insert(at(2, 2), 21);
        // Every item filed, its plan update not yet: still to finish.
        assert_eq!(step(&plan, &both, &none), Step::Finish(2));
        assert_eq!(step(&plan, &both, &BTreeSet::from([2])), Step::Done);
    }

    #[test]
    fn the_plan_update_carries_the_section_in_a_fence_jono_reads_no_dependency_in() {
        let section = "## Milestones\n\n### 2. Sharing\n\n1. Depends on #20 (#21)\n";
        let (title, body) = plan_update(2, section);
        assert_eq!(title, "Plan: record milestone 2's issues in docs/plan.md");
        assert!(
            body.contains(&format!("````markdown\n{section}````")),
            "{body}"
        );
        assert!(crate::jono::dependencies(30, &body).is_empty(), "{body}");
    }
}
