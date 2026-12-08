//! The first issues of a project made from a plan (`paja project make`), filed by `paja init
//! --connect` on the repository it just connected: in build order, each with the work label and
//! a `Depends on` line naming the real numbers of the issues it needs. Each one is recorded as
//! filed (`interview.filed`) before the next is filed, so a second connect after a failure files
//! only what is missing and never one twice. Once every one is filed, the project is recorded as
//! connected (`interview.connected`).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;

use crate::forge::{issue_number, Forge};
use crate::home::Home;
use crate::jono::dependencies;
use crate::mestari::interview::{self, PlannedIssue};

/// One of the plan's issues on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FiledIssue {
    pub number: u64,
    pub title: String,
    pub url: String,
}

/// File the plan of the project in `dir`, made by `paja project make`, on `forge`, the
/// repository `repo` just connected, with the work label `work`: every one of the plan's issues,
/// in order, those filed before included. None filed, and an empty list, for a project no
/// interview made.
pub(super) fn file_plan(
    home: &Home,
    forge: &impl Forge,
    dir: &Path,
    repo: &str,
    work: &str,
) -> Result<Vec<FiledIssue>> {
    let Some(plan) = interview::of_project(home, dir)? else {
        return Ok(Vec::new());
    };
    if plan.filed.len() < plan.issues.len() {
        let asked = forge.repo_name()?;
        if !asked.eq_ignore_ascii_case(repo) {
            bail!(
                "`gh` in {} names {asked}, not {repo}, the repository just connected; set \
                 {repo} as the default with `gh repo set-default {repo}` there, then run `paja \
                 init --connect {repo}` again",
                dir.display()
            );
        }
        crate::mestari::progress(&format!("init: filing the plan's issues on {repo}"));
    }
    let record = |place, number, url: &str| interview::filed(home, &plan, place, number, url);
    let issues = file(forge, work, &plan.issues, &plan.filed, record).with_context(|| {
        format!("filing the plan's issues on {repo}; run `paja init --connect {repo}` again to file the rest")
    })?;
    interview::connected(home, &plan, repo)?;
    Ok(issues)
}

/// File each of `issues` that `filed` (by place in the plan, from 1: number and URL) lacks, in
/// order, with `label`; `record` keeps each one filed before the next is. Every issue, in order.
fn file(
    forge: &impl Forge,
    label: &str,
    issues: &[PlannedIssue],
    filed: &BTreeMap<usize, (u64, String)>,
    mut record: impl FnMut(usize, u64, &str) -> Result<()>,
) -> Result<Vec<FiledIssue>> {
    let mut numbers: BTreeMap<usize, u64> = filed.iter().map(|(p, (n, _))| (*p, *n)).collect();
    let mut all = Vec::new();
    for (place, issue) in (1..).zip(issues) {
        let (number, url) = match filed.get(&place) {
            Some((number, url)) => (*number, url.clone()),
            None => {
                let body = body(issue, &numbers)?;
                let url = forge.open_issue(Some(label), &issue.title, &body)?;
                let number = issue_number(&url).ok_or_else(|| {
                    anyhow!("GitHub answered {url:?} for issue {place}, which names no issue")
                })?;
                record(place, number, &url).with_context(|| {
                    format!("issue {place} of the plan was filed as #{number} but not recorded")
                })?;
                (number, url)
            }
        };
        numbers.insert(place, number);
        all.push(FiledIssue {
            number,
            title: issue.title.clone(),
            url,
        });
    }
    Ok(all)
}

/// The body `issue` is filed with: its own, less any line Jono would read as a dependency (those
/// count by place in the plan), then a `Depends on` line naming the issues it needs by the
/// numbers in `numbers`, which every earlier issue has.
fn body(issue: &PlannedIssue, numbers: &BTreeMap<usize, u64>) -> Result<String> {
    let own: Vec<&str> = issue
        .body
        .lines()
        .filter(|line| dependencies(0, line).is_empty())
        .collect();
    let mut body = own.join("\n").trim().to_string();
    let needs = issue
        .depends_on
        .iter()
        .map(|place| {
            numbers.get(place).map(|n| format!("#{n}")).ok_or_else(|| {
                anyhow!(
                    "{:?} depends on issue {place} of the plan, which has no number",
                    issue.title
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if !needs.is_empty() {
        body.push_str(&format!("\n\nDepends on {}", needs.join(", ")));
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{file, FiledIssue};
    use crate::forge::fake::FakeForge;
    use crate::mestari::interview::PlannedIssue;

    fn planned(title: &str, body: &str, depends_on: &[usize]) -> PlannedIssue {
        PlannedIssue {
            title: title.into(),
            body: body.into(),
            depends_on: depends_on.to_vec(),
        }
    }

    fn four() -> Vec<PlannedIssue> {
        vec![
            planned("One", "The smallest piece.", &[]),
            planned("Two", "Next.\nDepends on #1", &[1]),
            planned("Three", "More.", &[]),
            planned("Four", "Last.", &[2, 3]),
        ]
    }

    #[test]
    fn issues_are_filed_in_order_with_the_label_and_real_numbers() {
        let forge = FakeForge::default();
        // The repository has issues already, so plan places and numbers differ.
        forge.put(1, "", &[]);
        forge.put(2, "", &[]);
        let filed = file(&forge, "factory", &four(), &BTreeMap::new(), |_, _, _| {
            Ok(())
        })
        .unwrap();
        let numbers: Vec<u64> = filed.iter().map(|f| f.number).collect();
        assert_eq!(numbers, [3, 4, 5, 6]);
        let state = forge.0.borrow();
        assert_eq!(state.issues[&3].title, "One");
        assert_eq!(state.issues[&3].body, "The smallest piece.");
        // The plan's own line, which counts by place, is replaced by the real one.
        assert_eq!(state.issues[&4].body, "Next.\n\nDepends on #3");
        assert_eq!(state.issues[&6].body, "Last.\n\nDepends on #4, #5");
        assert!(state.issues[&6].labels.contains("factory"));
    }

    #[test]
    fn a_second_run_after_a_failure_files_only_what_is_missing() {
        let forge = FakeForge::default();
        let mut kept = BTreeMap::new();
        let error = file(
            &forge,
            "factory",
            &four(),
            &BTreeMap::new(),
            |place, n, url: &str| {
                kept.insert(place, (n, url.to_string()));
                if place == 2 {
                    forge.fail("open_issue");
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("open_issue"), "{error}");
        assert_eq!(kept.len(), 2);
        assert_eq!(forge.0.borrow().issues.len(), 2);

        forge.0.borrow_mut().failing.clear();
        let mut again = Vec::new();
        let filed = file(&forge, "factory", &four(), &kept, |place, _, _| {
            again.push(place);
            Ok(())
        })
        .unwrap();
        assert_eq!(again, [3, 4]);
        let state = forge.0.borrow();
        assert_eq!(state.issues.len(), 4);
        assert_eq!(state.issues[&4].body, "Last.\n\nDepends on #2, #3");
        let titles: Vec<&str> = filed
            .iter()
            .map(|f: &FiledIssue| f.title.as_str())
            .collect();
        assert_eq!(titles, ["One", "Two", "Three", "Four"]);
    }
}
