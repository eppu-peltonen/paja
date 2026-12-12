//! How the plan's items name the person's spec: by its headings. [`Headings`] are the spec's
//! headings, each with its anchor on GitHub ([`anchor`]); [`check`] holds the plan's items to
//! them; and [`Headings::link`] is one as a link into the spec the project keeps at
//! [`SPEC_FILE`]. No file or process: the caller gives the spec's text.

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use super::coverage::{headings, key};
use super::plan::{ItemRef, Milestone};

/// Where a planned project keeps the person's spec, unchanged.
pub const SPEC_FILE: &str = "docs/spec.md";

/// The spec's headings in its order, each with its anchor on GitHub; none without a spec.
#[derive(Debug, Clone, Default)]
pub struct Headings(Vec<(String, String)>);

impl Headings {
    /// No headings, as a spec-less plan has.
    #[cfg(test)]
    pub const NONE: Headings = Headings(Vec::new());

    /// The headings of the spec `markdown`. A heading whose anchor an earlier one has gets
    /// `-1`, `-2` and so on after it, as GitHub gives it.
    pub fn of(markdown: Option<&str>) -> Self {
        let mut used: BTreeMap<String, usize> = BTreeMap::new();
        let all = markdown
            .map(headings)
            .unwrap_or_default()
            .into_iter()
            .map(|text| {
                let base = anchor(&text);
                let seen = used.entry(base.clone()).or_default();
                let unique = match *seen {
                    0 => base,
                    n => format!("{base}-{n}"),
                };
                *seen += 1;
                (text, unique)
            })
            .collect();
        Headings(all)
    }

    /// The first heading `named` names, by its words (leading `#`s, case, emphasis and code
    /// marks left out), as the spec writes it, with its anchor.
    fn find(&self, named: &str) -> Option<&(String, String)> {
        let named = key(named.trim_start_matches('#'));
        self.0.iter().find(|(text, _)| key(text) == named)
    }

    /// `heading` as a Markdown link to it in the spec of `repo` (`owner/name`) on its default
    /// branch; a heading the spec lacks as plain text.
    pub fn link(&self, repo: &str, heading: &str) -> String {
        match self.find(heading) {
            Some((text, anchor)) => {
                let text = text.replace('[', "\\[").replace(']', "\\]");
                format!("[{text}](https://github.com/{repo}/blob/HEAD/{SPEC_FILE}#{anchor})")
            }
            None => heading.to_string(),
        }
    }
}

/// GitHub's anchor for a heading: lower case, with every character but letters, digits, `_`,
/// `-` and spaces left out, and each space a `-`.
pub fn anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// `milestones` with every heading their items name written as `spec` writes it. Refused when
/// an item names a heading `spec` lacks, naming the item and the heading.
pub fn check(mut milestones: Vec<Milestone>, spec: &Headings) -> Result<Vec<Milestone>> {
    for (m, milestone) in (1..).zip(&mut milestones) {
        for (i, item) in (1..).zip(&mut milestone.items) {
            for heading in &mut item.spec {
                let Some((text, _)) = spec.find(heading) else {
                    let at = ItemRef {
                        milestone: m,
                        item: i,
                    };
                    bail!(
                        "item {at} of the plan names the spec heading {heading:?}, which the \
                         spec doesn't have; name only headings the spec has, as it writes them"
                    );
                };
                heading.clone_from(text);
            }
        }
    }
    Ok(milestones)
}

#[cfg(test)]
mod tests {
    use super::{anchor, check, Headings};
    use crate::mestari::interview::plan::{ItemKind, Milestone, PlannedIssue};

    #[test]
    fn an_anchor_is_githubs_for_numbers_punctuation_and_letters_beyond_ascii() {
        assert_eq!(anchor("10.4 Checks per member"), "104-checks-per-member");
        assert_eq!(anchor("What's *new*? (v2)"), "whats-new-v2");
        assert_eq!(anchor("Mökki & Sauna"), "mökki--sauna");
        assert_eq!(anchor("`snake_case` and-dash"), "snake_case-and-dash");
        assert_eq!(anchor("Ärrä: ÅÄÖ"), "ärrä-åäö");
    }

    #[test]
    fn a_repeated_heading_gets_a_number_and_a_link_names_the_repository() {
        let spec = Headings::of(Some(
            "# Game\n\n## Rules\n\n```\n## Rules\n```\n\n### Rules\n",
        ));
        assert_eq!(
            spec.0
                .iter()
                .map(|(_, anchor)| anchor.as_str())
                .collect::<Vec<_>>(),
            ["game", "rules", "rules-1"]
        );
        assert_eq!(
            spec.link("acme/game", "## rules"),
            "[Rules](https://github.com/acme/game/blob/HEAD/docs/spec.md#rules)"
        );
        assert_eq!(spec.link("acme/game", "Gone"), "Gone");
    }

    fn naming(spec: &[&str]) -> Vec<Milestone> {
        let item = PlannedIssue {
            title: "Solve".into(),
            build: "B".into(),
            done_when: vec![],
            spec: spec.iter().map(|s| s.to_string()).collect(),
            depends_on: vec![],
            kind: ItemKind::Build,
        };
        vec![Milestone {
            title: "M".into(),
            goal: "G".into(),
            items: vec![item.clone(), item],
        }]
    }

    #[test]
    fn an_item_naming_a_heading_the_spec_lacks_is_refused_with_the_heading() {
        let spec = Headings::of(Some("# Solver\n\n## 10.4 Checks per **member**\n"));
        let checked = check(naming(&["10.4 checks per member"]), &spec).unwrap();
        assert_eq!(checked[0].items[1].spec, ["10.4 Checks per **member**"]);
        let err = check(naming(&["Solver", "11 Loads"]), &spec)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("item 1.1 of the plan names the spec heading \"11 Loads\""),
            "{err}"
        );
        let err = check(naming(&["Solver"]), &Headings::of(None)).unwrap_err();
        assert!(err.to_string().contains("\"Solver\""), "{err}");
    }
}
