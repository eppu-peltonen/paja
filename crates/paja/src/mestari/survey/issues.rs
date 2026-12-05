//! The survey's issues: each finding filed as a GitHub issue titled `Survey: <title>` and
//! carrying no label, so it shows among the repository's issues as a survey finding but Jono
//! doesn't take it as work until the person adds the work label; closing it drops it. A
//! finding an open survey issue already has, by its title, is not filed again.

use std::path::Path;

use serde::Serialize;

use super::SurveyFinding;
use crate::forge::{Forge, OpenIssue};
use crate::redact::{public_places, redact, user_homes};

/// What opens a survey issue's title, so it reads as a survey finding among the issues.
pub const PREFIX: &str = "Survey: ";

/// What became of a finding on the forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Filing {
    /// Filed by this survey, as the issue at `url`.
    Filed { url: String },
    /// An open survey issue, at `url`, already has it, so it wasn't filed again.
    AlreadyOpen { url: String },
    /// Filing it failed: why. The finding is still in the survey's output.
    Failed { error: String },
}

/// A finding and what became of it on the forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FiledFinding {
    #[serde(flatten)]
    pub finding: SurveyFinding,
    pub issue: Filing,
}

/// Where a survey files: the forge, what it already holds and what goes in each body.
pub(super) struct Filer<'a> {
    pub forge: &'a dyn Forge,
    /// The open survey issues, as [`open`] read them before the agent ran.
    pub open: Vec<OpenIssue>,
    /// The repository's work label, which the body tells the person to add.
    pub work_label: &'a str,
    /// The default branch's commit the survey read.
    pub base: &'a str,
    /// The checkout and the factory home, named in a body instead of shown.
    pub repo: &'a Path,
    pub factory_home: &'a Path,
}

/// The open survey issues on `forge`.
pub(super) fn open(forge: &dyn Forge) -> anyhow::Result<Vec<OpenIssue>> {
    forge.open_issues_titled(PREFIX)
}

/// The titles of the `open` survey issues, without [`PREFIX`], for the agent to leave alone.
pub(super) fn open_titles(open: &[OpenIssue]) -> Vec<String> {
    open.iter()
        .map(|i| i.title.strip_prefix(PREFIX).unwrap_or(&i.title).to_string())
        .collect()
}

impl Filer<'_> {
    /// File each of `findings` that no open survey issue has, in order; a finding repeated in
    /// `findings` is filed once.
    pub(super) fn file(mut self, findings: Vec<SurveyFinding>) -> Vec<FiledFinding> {
        findings
            .into_iter()
            .map(|finding| {
                let issue = self.file_one(&finding);
                FiledFinding { finding, issue }
            })
            .collect()
    }

    fn file_one(&mut self, finding: &SurveyFinding) -> Filing {
        let title = self.public(&format!("{PREFIX}{}", finding.title));
        if let Some(open) = self.open.iter().find(|i| same(&i.title, &title)) {
            return Filing::AlreadyOpen {
                url: open.url.clone(),
            };
        }
        match self.forge.open_issue(None, &title, &self.body(finding)) {
            Ok(url) => {
                self.open.push(OpenIssue {
                    number: 0,
                    title,
                    body: String::new(),
                    url: url.clone(),
                    labels: Vec::new(),
                    author: None,
                });
                Filing::Filed { url }
            }
            Err(err) => Filing::Failed {
                error: crate::gh::clip(&format!("{err:#}")),
            },
        }
    }

    /// The issue's body: the spec, then what the survey found and what the person does next.
    fn body(&self, finding: &SurveyFinding) -> String {
        let base = &self.base[..self.base.len().min(7)];
        self.public(&format!(
            "{spec}\n\n---\n\n\
             **Rule:** {rule}\n\n**Evidence:** {evidence}\n\n**Cost:** {cost}\n\n\
             Filed by `paja survey`, which read the default branch at {base}. It has no label, so \
             Paja doesn't build it: add the `{label}` label to have it built, or close it.",
            spec = finding.spec,
            rule = finding.rule,
            evidence = finding.evidence,
            cost = finding.cost,
            label = self.work_label,
        ))
    }

    /// `text` fit for a public issue: tokens redacted, local paths named, mentions made inert.
    fn public(&self, text: &str) -> String {
        let homes = user_homes();
        redact(text, &public_places(self.factory_home, self.repo, &homes)).replace('@', "@\u{200b}")
    }
}

/// Whether two survey titles name the same finding: alike but for letter case and spacing.
fn same(a: &str, b: &str) -> bool {
    let key = |t: &str| {
        t.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    key(a) == key(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::fake::FakeForge;

    fn finding(title: &str) -> SurveyFinding {
        SurveyFinding {
            rule: "6. Units stay small.".into(),
            title: title.into(),
            paths: vec!["src/run.rs".into()],
            evidence: "one function of 1,017 lines".into(),
            cost: "every change to a round".into(),
            spec: "## Goal\n\nSplit it.\n\nTouches: src/run.rs".into(),
        }
    }

    fn filer<'a>(forge: &'a FakeForge, open: Vec<OpenIssue>) -> Filer<'a> {
        Filer {
            forge,
            open,
            work_label: "paja",
            base: "0123456789abcdef",
            repo: Path::new("/nowhere/app"),
            factory_home: Path::new("/nowhere/home"),
        }
    }

    #[test]
    fn each_finding_is_filed_unlabelled_and_titled_as_a_survey_finding() {
        let forge = FakeForge::default();
        let filed = filer(&forge, Vec::new()).file(vec![finding("Split the round loop")]);
        let Filing::Filed { url } = &filed[0].issue else {
            panic!("{filed:?}")
        };
        assert!(url.ends_with("/issues/1"), "{url}");
        let state = forge.0.borrow();
        let issue = &state.issues[&1];
        assert_eq!(issue.title, "Survey: Split the round loop");
        assert!(issue.labels.is_empty(), "{:?}", issue.labels);
        assert!(issue
            .body
            .starts_with("## Goal\n\nSplit it.\n\nTouches: src/run.rs\n\n---"));
        for part in [
            "**Rule:** 6. Units stay small.",
            "**Evidence:** one function of 1,017 lines",
            "**Cost:** every change to a round",
            "at 0123456",
            "add the `paja` label to have it built, or close it",
        ] {
            assert!(issue.body.contains(part), "{part:?} not in {}", issue.body);
        }
    }

    #[test]
    fn a_finding_an_open_survey_issue_has_is_not_filed_again() {
        let forge = FakeForge::default();
        forge.put(7, "spec", &[]);
        forge.0.borrow_mut().issues.get_mut(&7).unwrap().title =
            "Survey: split  the ROUND loop".into();
        forge.put(8, "spec", &["paja"]);
        forge.0.borrow_mut().issues.get_mut(&8).unwrap().title = "Name the stages".into();
        let open = open(&forge).unwrap();
        assert_eq!(open.len(), 1, "only survey issues: {open:?}");
        assert_eq!(open_titles(&open), ["split  the ROUND loop"]);
        let filed = filer(&forge, open).file(vec![
            finding("Split the round loop"),
            finding("Name the stages"),
            finding("Name  the stages"),
        ]);
        assert!(
            matches!(&filed[0].issue, Filing::AlreadyOpen { url } if url.ends_with("/issues/7")),
            "{filed:?}"
        );
        assert!(
            matches!(&filed[1].issue, Filing::Filed { url } if url.ends_with("/issues/9")),
            "a title outside the survey's doesn't count: {filed:?}"
        );
        assert!(
            matches!(&filed[2].issue, Filing::AlreadyOpen { url } if url.ends_with("/issues/9")),
            "filed once in one survey: {filed:?}"
        );
        assert_eq!(forge.0.borrow().issues.len(), 3);
    }

    #[test]
    fn a_failed_filing_keeps_the_finding_with_its_error() {
        let forge = FakeForge::default();
        forge.fail("open_issue");
        let filed = filer(&forge, Vec::new()).file(vec![finding("Split")]);
        assert!(
            matches!(&filed[0].issue, Filing::Failed { .. }),
            "{filed:?}"
        );
        assert_eq!(filed[0].finding.title, "Split");
        let json = serde_json::to_value(&filed[0]).unwrap();
        assert_eq!(json["issue"]["state"], "failed", "{json}");
        assert_eq!(json["title"], "Split", "{json}");
    }

    #[test]
    fn an_issue_names_local_paths_and_mentions_nobody() {
        let forge = FakeForge::default();
        let mut found = finding("Ask @bob about /nowhere/app/src");
        found.evidence = "see /nowhere/home/events.jsonl".into();
        filer(&forge, Vec::new()).file(vec![found]);
        let state = forge.0.borrow();
        let issue = &state.issues[&1];
        assert_eq!(
            issue.title,
            "Survey: Ask @\u{200b}bob about <repository>/src"
        );
        assert!(
            issue.body.contains("see <factory home>/events.jsonl"),
            "{}",
            issue.body
        );
    }
}
