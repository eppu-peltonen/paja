//! The plan's shape: its milestones, each a few items, and the items an item depends on, named
//! `<milestone>.<item>` (from 1). Owns the limits a plan is held to, the check of the agent's
//! milestones against them, and how a plan recorded before milestones (a flat `issues` list)
//! replays: as one milestone holding those issues.

use std::fmt;
use std::ops::RangeInclusive;

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use super::tree::Decision;

/// The fewest and most milestones a plan holds.
pub const MILESTONES: RangeInclusive<usize> = 1..=8;
/// The fewest and most items a milestone holds.
pub const ITEMS: RangeInclusive<usize> = 2..=15;

/// An item of the plan by its place: its milestone and its place in that milestone, from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemRef {
    pub milestone: usize,
    pub item: usize,
}

impl fmt::Display for ItemRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.milestone, self.item)
    }
}

impl std::str::FromStr for ItemRef {
    type Err = anyhow::Error;

    /// `<milestone>.<item>`, both from 1.
    fn from_str(text: &str) -> Result<Self> {
        let place = |part: &str| part.trim().parse::<usize>().ok().filter(|&n| n > 0);
        let (milestone, item) = text
            .split_once('.')
            .and_then(|(m, i)| Some((place(m)?, place(i)?)))
            .ok_or_else(|| anyhow!("{text:?} is not `<milestone>.<item>`"))?;
        Ok(ItemRef { milestone, item })
    }
}

impl Serialize for ItemRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ItemRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Who takes a plan item's step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// Paja builds it: filed with the work label, and done when checks and a reviewer confirm it.
    #[default]
    Build,
    /// A step only the person can take (a playtest, an account, a licence, a choice): filed with
    /// no label, for them; the build items that depend on it wait until they close it.
    Person,
}

/// One item of a milestone, filed as one issue; `depends_on` names earlier items. An item of a
/// plan written before kinds is a build item; one written before the body's sections holds its
/// whole body in `build` and no `done_when` or `spec`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedIssue {
    pub title: String,
    /// What to build; for a person item, what is needed from them.
    #[serde(alias = "body")]
    pub build: String,
    /// How to tell it is done, one check a line.
    #[serde(default)]
    pub done_when: Vec<String>,
    /// The spec's headings it implements, as the spec writes them.
    #[serde(default)]
    pub spec: Vec<String>,
    pub depends_on: Vec<ItemRef>,
    #[serde(default)]
    pub kind: ItemKind,
}

/// One milestone of the plan: what it reaches, and its items in build order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Milestone {
    pub title: String,
    pub goal: String,
    pub items: Vec<PlannedIssue>,
}

/// The plan an interview ends with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Recorded")]
pub struct Plan {
    pub summary: String,
    pub users: String,
    pub stories: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub decisions: Vec<Decision>,
    /// The languages and frameworks the code is written in, which its skeleton is made for.
    pub stacks: Vec<String>,
    /// A short name for every technology the plan uses, for the person. Replay fills it from
    /// `stacks` in a plan written before it was asked for, so every reader finds it filled.
    #[serde(default)]
    pub technologies: Vec<String>,
    /// What every change must keep (licences, what may not be copied, target runtimes, units,
    /// determinism), one line each; filed into every build item. Empty in a plan written before
    /// them.
    #[serde(default)]
    pub rules: Vec<String>,
    pub milestones: Vec<Milestone>,
    /// Where each part of the person's spec is, in the spec's order; empty without a spec.
    #[serde(default)]
    pub coverage: Vec<Covered>,
    /// The parts of the spec the plan left without a place even after it was sent back once,
    /// shown to the person rather than dropped.
    #[serde(default)]
    pub not_covered: Vec<String>,
}

/// One part of the spec and where the plan puts it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Covered {
    pub part: String,
    #[serde(rename = "where")]
    pub place: Place,
}

/// Where the plan puts a part of the spec, written `<milestone>.<item>`, `out of scope` or
/// `not built: <why>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The item that builds it.
    Item(ItemRef),
    /// Out of scope; the plan's `out_of_scope` names it.
    OutOfScope,
    /// Not work to build (a pitch, a market note, a risk, a question the decisions answer), and
    /// why.
    NotBuilt(String),
}

const OUT_OF_SCOPE: &str = "out of scope";
const NOT_BUILT: &str = "not built:";

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Place::Item(at) => write!(f, "{at}"),
            Place::OutOfScope => f.write_str(OUT_OF_SCOPE),
            Place::NotBuilt(why) => write!(f, "{NOT_BUILT} {why}"),
        }
    }
}

impl std::str::FromStr for Place {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.eq_ignore_ascii_case(OUT_OF_SCOPE) {
            return Ok(Place::OutOfScope);
        }
        let head = text.get(..NOT_BUILT.len());
        if head.is_some_and(|h| h.eq_ignore_ascii_case(NOT_BUILT)) {
            let why = text[NOT_BUILT.len()..].trim();
            if why.is_empty() {
                bail!("{text:?} doesn't say why it is not built");
            }
            return Ok(Place::NotBuilt(why.to_string()));
        }
        text.parse().map(Place::Item).map_err(|_| {
            anyhow!("{text:?} is not `<milestone>.<item>`, `out of scope` or `not built: <why>`")
        })
    }
}

impl Serialize for Place {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Place {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl Plan {
    /// The item at `at`, if the plan has one there.
    pub fn item(&self, at: ItemRef) -> Option<&PlannedIssue> {
        let milestone = self.milestones.get(at.milestone.checked_sub(1)?)?;
        milestone.items.get(at.item.checked_sub(1)?)
    }
}

/// A plan as the log holds it: with `milestones`, or from before them with a flat `issues` list.
#[derive(Deserialize)]
struct Recorded {
    summary: String,
    users: String,
    stories: Vec<String>,
    out_of_scope: Vec<String>,
    decisions: Vec<Decision>,
    stacks: Vec<String>,
    #[serde(default)]
    technologies: Vec<String>,
    #[serde(default)]
    rules: Vec<String>,
    #[serde(default)]
    milestones: Vec<Milestone>,
    #[serde(default)]
    issues: Vec<FlatIssue>,
    #[serde(default)]
    coverage: Vec<Covered>,
    #[serde(default)]
    not_covered: Vec<String>,
}

/// An issue of a plan written before milestones: `depends_on` counts places in its flat list.
#[derive(Deserialize)]
struct FlatIssue {
    title: String,
    body: String,
    depends_on: Vec<usize>,
}

impl From<Recorded> for Plan {
    fn from(r: Recorded) -> Self {
        let mut milestones = r.milestones;
        if milestones.is_empty() && !r.issues.is_empty() {
            let items = r
                .issues
                .into_iter()
                .map(|issue| PlannedIssue {
                    title: issue.title,
                    build: issue.body,
                    done_when: Vec::new(),
                    spec: Vec::new(),
                    depends_on: issue
                        .depends_on
                        .into_iter()
                        .map(|item| ItemRef { milestone: 1, item })
                        .collect(),
                    kind: ItemKind::Build,
                })
                .collect();
            milestones.push(Milestone {
                title: "The first issues".to_string(),
                goal: "The smallest end-to-end piece, then what builds on it.".to_string(),
                items,
            });
        }
        Plan {
            summary: r.summary,
            users: r.users,
            stories: r.stories,
            out_of_scope: r.out_of_scope,
            decisions: r.decisions,
            stacks: r.stacks,
            technologies: r.technologies,
            rules: r.rules,
            milestones,
            coverage: r.coverage,
            not_covered: r.not_covered,
        }
    }
}

/// A milestone as the plan agent gives it, its dependencies not read yet.
#[derive(Debug, Deserialize)]
pub struct AnsweredMilestone {
    title: String,
    goal: String,
    items: Vec<AnsweredItem>,
}

/// An item as the plan agent gives it.
#[derive(Debug, Deserialize)]
struct AnsweredItem {
    title: String,
    /// An answer in the shape before the body's sections gives one `body`, read as this.
    #[serde(alias = "body")]
    build: String,
    #[serde(default)]
    done_when: Vec<String>,
    #[serde(default)]
    spec: Vec<String>,
    depends_on: Vec<String>,
    /// The schema asks for it; an answer without it is a build item.
    #[serde(default)]
    kind: ItemKind,
}

/// The agent's `answered` milestones, held to the limits: [`MILESTONES`] milestones of [`ITEMS`]
/// items each, every item titled and depending only on earlier items. Refused otherwise, naming
/// the milestone and the item.
pub fn milestones(answered: Vec<AnsweredMilestone>) -> Result<Vec<Milestone>> {
    let count = answered.len();
    if !MILESTONES.contains(&count) {
        bail!(
            "the plan has {count} milestones, not {} to {}",
            MILESTONES.start(),
            MILESTONES.end()
        );
    }
    let mut milestones: Vec<Milestone> = Vec::new();
    for (m, milestone) in (1..).zip(answered) {
        if milestone.title.trim().is_empty() {
            bail!("milestone {m} of the plan has no title");
        }
        let count = milestone.items.len();
        if !ITEMS.contains(&count) {
            bail!(
                "milestone {m} of the plan has {count} items, not {} to {}; split or merge them",
                ITEMS.start(),
                ITEMS.end()
            );
        }
        let mut items = Vec::new();
        for (i, item) in (1..).zip(milestone.items) {
            let here = ItemRef {
                milestone: m,
                item: i,
            };
            if item.title.trim().is_empty() {
                bail!("item {here} of the plan has no title");
            }
            let depends_on = item
                .depends_on
                .iter()
                .map(|d| {
                    let on: ItemRef = d
                        .parse()
                        .map_err(|e| anyhow!("item {here} of the plan depends on {e}"))?;
                    let earlier = on < here
                        && (on.milestone == m && on.item < i
                            || milestones
                                .get(on.milestone - 1)
                                .is_some_and(|earlier| on.item <= earlier.items.len()));
                    if !earlier {
                        bail!(
                            "item {here} of the plan depends on {on}, which is not an earlier item"
                        );
                    }
                    Ok(on)
                })
                .collect::<Result<Vec<_>>>()?;
            items.push(PlannedIssue {
                title: item.title,
                build: item.build.trim().to_string(),
                done_when: lines(item.done_when),
                spec: lines(item.spec),
                depends_on,
                kind: item.kind,
            });
        }
        milestones.push(Milestone {
            title: milestone.title.trim().to_string(),
            goal: milestone.goal.trim().to_string(),
            items,
        });
    }
    Ok(milestones)
}

/// `items` each on one line, its whitespace runs made single spaces, the empty ones left out.
pub fn lines(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{milestones, ItemRef, Plan};

    fn items(n: usize) -> Vec<serde_json::Value> {
        (0..n)
            .map(|_| json!({"title": "Slice", "body": "B", "depends_on": []}))
            .collect()
    }

    fn check(answer: serde_json::Value) -> Result<Vec<super::Milestone>, String> {
        milestones(serde_json::from_value(answer).unwrap()).map_err(|e| e.to_string())
    }

    #[test]
    fn a_plan_in_milestones_parses_with_its_dependencies() {
        let mut second = items(2);
        second[1]["depends_on"] = json!(["1.2", "2.1"]);
        let made = check(json!([
            {"title": "Walking skeleton", "goal": "One screen.", "items": items(3)},
            {"title": "More", "goal": "G", "items": second}
        ]))
        .unwrap();
        assert_eq!(made.len(), 2);
        assert_eq!(made[0].items.len(), 3);
        let on: Vec<String> = made[1].items[1]
            .depends_on
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(on, ["1.2", "2.1"]);
    }

    #[test]
    fn a_milestone_of_one_or_sixteen_items_is_refused_by_its_number() {
        let err = check(json!([
            {"title": "A", "goal": "G", "items": items(2)},
            {"title": "B", "goal": "G", "items": items(1)}
        ]))
        .unwrap_err();
        assert!(
            err.contains("milestone 2 of the plan has 1 items, not 2 to 15"),
            "{err}"
        );
        let err = check(json!([{"title": "A", "goal": "G", "items": items(16)}])).unwrap_err();
        assert!(
            err.contains("milestone 1 of the plan has 16 items"),
            "{err}"
        );
        let err = check(json!([])).unwrap_err();
        assert!(err.contains("0 milestones, not 1 to 8"), "{err}");
    }

    #[test]
    fn an_item_may_depend_only_on_an_earlier_item_that_is_there() {
        let depending = |on: &str| {
            let mut first = items(3);
            first[1]["depends_on"] = json!([on]);
            check(json!([
                {"title": "A", "goal": "G", "items": first},
                {"title": "B", "goal": "G", "items": items(2)}
            ]))
        };
        assert!(depending("1.1").is_ok());
        for later in ["1.2", "1.3", "2.1"] {
            let err = depending(later).unwrap_err();
            assert!(
                err.contains(&format!(
                    "item 1.2 of the plan depends on {later}, which is not an earlier item"
                )),
                "{err}"
            );
        }
        let mut second = items(2);
        second[0]["depends_on"] = json!(["1.9"]);
        let err = check(json!([
            {"title": "A", "goal": "G", "items": items(2)},
            {"title": "B", "goal": "G", "items": second}
        ]))
        .unwrap_err();
        assert!(err.contains("item 2.1 of the plan depends on 1.9"), "{err}");
        let err = depending("one").unwrap_err();
        assert!(
            err.contains("item 1.2 of the plan depends on \"one\""),
            "{err}"
        );
    }

    #[test]
    fn a_flat_plan_from_an_older_log_replays_as_one_milestone() {
        let plan: Plan = serde_json::from_value(json!({
            "summary": "S", "users": "U", "stories": [], "out_of_scope": [], "decisions": [],
            "stacks": ["rust"], "issues": [
                {"title": "One", "body": "B", "depends_on": []},
                {"title": "Two", "body": "B", "depends_on": [1]}
            ]
        }))
        .unwrap();
        assert_eq!(plan.milestones.len(), 1);
        let titles: Vec<&str> = plan.milestones[0]
            .items
            .iter()
            .map(|i| i.title.as_str())
            .collect();
        assert_eq!(titles, ["One", "Two"]);
        let two = plan
            .item(ItemRef {
                milestone: 1,
                item: 2,
            })
            .unwrap();
        assert_eq!(
            two.depends_on,
            [ItemRef {
                milestone: 1,
                item: 1
            }]
        );
        // Written again, it is a plan in milestones and reads back the same.
        let again: Plan = serde_json::from_value(serde_json::to_value(&plan).unwrap()).unwrap();
        assert_eq!(again, plan);
    }
}
