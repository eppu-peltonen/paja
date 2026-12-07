//! Huolto's issues: each finding filed as a GitHub issue titled `Huolto: <title>` and carrying
//! no label, so it shows among the repository's issues as a Huolto finding but Jono doesn't
//! take it as work until the person adds the work label; closing it drops it. A finding an open
//! Huolto issue already has, by its title, is not filed again; an open `Survey: <title>` issue,
//! as earlier surveys titled them, counts too. Only those opened by an account that can write to
//! the repository count, so a stranger can neither hold a finding back nor fill the agent's
//! prompt.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use super::SurveyFinding;
use crate::comment::public_text;
use crate::forge::Forge;

/// What opens a Huolto issue's title, so it reads as a Huolto finding among the issues.
pub const PREFIX: &str = "Huolto: ";
/// What opened the title of an issue an earlier `paja survey` filed.
const OLD_PREFIX: &str = "Survey: ";
/// The most open survey titles the agent is shown, newest first.
const SHOWN: usize = 50;
/// The most characters of the finding's title in an issue's title, which GitHub holds to 256
/// with [`PREFIX`] and the cut's mark.
const MAX_TITLE: usize = 230;
/// The most characters of the spec in an issue's body, and of its why, its evidence and its cost
/// each: with the rule and the frame they stay under GitHub's 65,536.
const MAX_SPEC: usize = 55_000;
const MAX_PART: usize = 2_000;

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

/// An open survey issue: its title and URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mestari) struct OpenSurvey {
    title: String,
    url: String,
}

/// Where a survey files: the forge, what it already holds and what goes in each body.
pub(in crate::mestari) struct Filer<'a> {
    pub forge: &'a dyn Forge,
    /// The open survey issues, as [`open`] read them before the agent ran.
    pub open: Vec<OpenSurvey>,
    /// The repository's work label, which the body tells the person to add.
    pub work_label: &'a str,
    /// The default branch's commit the survey read.
    pub base: &'a str,
    /// The checkout and the factory home, named in a body instead of shown.
    pub repo: &'a Path,
    pub factory_home: &'a Path,
}

/// The open Huolto issues on `forge`, newest first, then the open `Survey:` ones, of authors who
/// can write to it. An error when an author's permission can't be read, since leaving their
/// issues out would file their findings again.
pub(in crate::mestari) fn open(forge: &dyn Forge) -> anyhow::Result<Vec<OpenSurvey>> {
    let mut writers: BTreeMap<String, bool> = BTreeMap::new();
    let mut open: Vec<OpenSurvey> = Vec::new();
    let mut issues = forge.open_issues_titled(PREFIX)?;
    issues.extend(forge.open_issues_titled(OLD_PREFIX)?);
    for issue in issues {
        if open.iter().any(|o| o.url == issue.url) {
            continue;
        }
        let Some(login) = issue.author_login() else {
            continue;
        };
        let writes = match writers.get(login) {
            Some(writes) => *writes,
            None => {
                let Some(writes) = forge.can_write(login) else {
                    anyhow::bail!(
                        "couldn't read whether {login}, who opened {}, can write to the \
                         repository",
                        issue.url
                    );
                };
                writers.insert(login.to_string(), writes);
                writes
            }
        };
        if writes {
            open.push(OpenSurvey {
                title: issue.title,
                url: issue.url,
            });
        }
    }
    Ok(open)
}

/// The titles of the first [`SHOWN`] `open` issues, without their prefix, for the agent to
/// leave alone, and how many more there are.
pub(in crate::mestari) fn open_titles(open: &[OpenSurvey]) -> (Vec<String>, usize) {
    let shown = open
        .iter()
        .take(SHOWN)
        .map(|i| unprefixed(&i.title).to_string())
        .collect();
    (shown, open.len().saturating_sub(SHOWN))
}

impl Filer<'_> {
    /// File each of `findings` that no open survey issue has, in order; a finding repeated in
    /// `findings` is filed once.
    pub(in crate::mestari) fn file(mut self, findings: Vec<SurveyFinding>) -> Vec<FiledFinding> {
        findings
            .into_iter()
            .map(|finding| {
                let issue = self.file_one(&finding);
                FiledFinding { finding, issue }
            })
            .collect()
    }

    fn file_one(&mut self, finding: &SurveyFinding) -> Filing {
        let title = finding
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let title = format!("{PREFIX}{}", self.public(&title, MAX_TITLE));
        let found = |i: &&OpenSurvey| same(unprefixed(&i.title), unprefixed(&title));
        if let Some(open) = self.open.iter().find(found) {
            return Filing::AlreadyOpen {
                url: open.url.clone(),
            };
        }
        match self.forge.open_issue(None, &title, &self.body(finding)) {
            Ok(url) => {
                self.open.push(OpenSurvey {
                    title,
                    url: url.clone(),
                });
                Filing::Filed { url }
            }
            Err(err) => Filing::Failed {
                error: crate::gh::clip(&format!("{err:#}")),
            },
        }
    }

    /// The issue's body: why it is worth doing, which the person decides by, then the spec, then
    /// what the survey measured and what the person does next.
    fn body(&self, finding: &SurveyFinding) -> String {
        let base = &self.base[..self.base.len().min(7)];
        format!(
            "## Why\n\n{why}\n\n{spec}\n\n---\n\n\
             **Rule:**\n\n{rule}\n\n**Evidence:**\n\n{evidence}\n\n**Cost:**\n\n{cost}\n\n\
             Filed by `paja huolto`, which read the default branch at {base}. It has no label, so \
             Paja doesn't build it: add the `{label}` label to have it built, or close it.",
            why = closed(&self.public(&finding.why, MAX_PART)),
            spec = closed(&self.public(&finding.spec, MAX_SPEC)),
            rule = closed(&self.public(&finding.rule, MAX_TITLE)),
            evidence = closed(&self.public(&finding.evidence, MAX_PART)),
            cost = closed(&self.public(&finding.cost, MAX_PART)),
            label = self.work_label,
        )
    }

    /// `text` made public ([`public_text`]), then cut to `max` characters.
    fn public(&self, text: &str, max: usize) -> String {
        cut(&public_text(text, self.repo, self.factory_home), max)
    }
}

/// `text` cut to at most `max` characters, saying so when it was.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{kept} (cut short)")
}

/// `text`, which starts a Markdown block, with the code fence it leaves open, if any, closed by
/// the same marker, so the frame that follows it in the body doesn't read as code. As in
/// CommonMark, a fence is a line indented at most three spaces that opens with three or more of
/// `` ` `` (with no `` ` `` after them) or `~`, and closes with at least as many of the same,
/// alone on its line.
fn closed(text: &str) -> String {
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let line = line.trim();
        let Some(mark) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            continue;
        };
        if indent > 3 {
            continue;
        }
        let run = line.chars().take_while(|c| *c == mark).count();
        let info = &line[run * mark.len_utf8()..];
        match open {
            None if run >= 3 && !(mark == '`' && info.contains('`')) => open = Some((mark, run)),
            Some((at, len)) if at == mark && run >= len && run == line.chars().count() => {
                open = None
            }
            _ => {}
        }
    }
    match open {
        Some((mark, len)) => format!("{text}\n{}", mark.to_string().repeat(len)),
        None => text.to_string(),
    }
}

/// `title` without its [`PREFIX`] or [`OLD_PREFIX`], in any letter case.
fn unprefixed(title: &str) -> &str {
    [PREFIX, OLD_PREFIX]
        .iter()
        .find_map(|prefix| {
            let head = title.get(..prefix.len())?;
            head.eq_ignore_ascii_case(prefix)
                .then(|| &title[prefix.len()..])
        })
        .unwrap_or(title)
}

/// Whether two titles name the same finding: alike but for letter case and spacing.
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
            why: "A change to a round breaks another.\n\nSplit, each is safe alone.".into(),
            paths: vec!["src/run.rs".into()],
            evidence: "one function of 1,017 lines".into(),
            cost: "every change to a round".into(),
            spec: "## Goal\n\nSplit it.\n\nTouches: src/run.rs".into(),
        }
    }

    fn filer<'a>(forge: &'a FakeForge, open: Vec<OpenSurvey>) -> Filer<'a> {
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
        assert_eq!(issue.title, "Huolto: Split the round loop");
        assert!(issue.labels.is_empty(), "{:?}", issue.labels);
        assert!(
            issue.body.starts_with(
                "## Why\n\nA change to a round breaks another.\n\nSplit, each is safe alone.\n\n\
                 ## Goal\n\nSplit it.\n\nTouches: src/run.rs\n\n---"
            ),
            "the why comes first: {}",
            issue.body
        );
        for part in [
            "**Rule:**\n\n6. Units stay small.",
            "**Evidence:**\n\none function of 1,017 lines",
            "**Cost:**\n\nevery change to a round",
            "at 0123456",
            "add the `paja` label to have it built, or close it",
        ] {
            assert!(issue.body.contains(part), "{part:?} not in {}", issue.body);
        }
    }

    #[test]
    fn a_finding_an_open_survey_issue_has_is_not_filed_again() {
        let forge = FakeForge::default();
        let titled = |number: u64, title: &str, labels: &[&str]| {
            forge.put(number, "spec", labels);
            forge.0.borrow_mut().issues.get_mut(&number).unwrap().title = title.into();
        };
        titled(7, "survey: split  the ROUND loop", &[]);
        titled(4, "HUOLTO: parse once", &[]);
        titled(8, "Name the stages", &["paja"]);
        // A stranger's survey issue holds nothing back.
        forge.put_by(5, "spec", &[], Some("mallory"));
        forge.0.borrow_mut().issues.get_mut(&5).unwrap().title = "Survey: Name the stages".into();
        forge.0.borrow_mut().read_only.insert("mallory".into());
        // So is one whose author's account is gone.
        forge.put_by(6, "spec", &[], None);
        forge.0.borrow_mut().issues.get_mut(&6).unwrap().title = "Survey: Name the stages".into();
        let open = open(&forge).unwrap();
        assert_eq!(open.len(), 2, "only writers' issues: {open:?}");
        // Huolto's own issues first, then those an earlier survey filed.
        assert_eq!(
            open_titles(&open),
            (
                vec![
                    "parse once".to_string(),
                    "split  the ROUND loop".to_string()
                ],
                0
            )
        );
        let filed = filer(&forge, open).file(vec![
            finding("Split the round loop"),
            finding("Name the stages"),
            finding("Name  the stages"),
            finding("Parse once"),
        ]);
        assert!(
            matches!(&filed[3].issue, Filing::AlreadyOpen { url } if url.ends_with("/issues/4")),
            "{filed:?}"
        );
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
        assert_eq!(forge.0.borrow().issues.len(), 6);
    }

    #[test]
    fn an_author_whose_permission_cant_be_read_stops_the_survey_before_its_agent() {
        let forge = FakeForge::default();
        forge.put(3, "spec", &[]);
        forge.0.borrow_mut().issues.get_mut(&3).unwrap().title = "Survey: Split".into();
        forge
            .0
            .borrow_mut()
            .unreadable
            .insert(crate::forge::fake::LOGIN.into());
        let err = open(&forge).unwrap_err().to_string();
        assert!(err.contains("can write to the repository"), "{err}");
    }

    #[test]
    fn a_fence_left_open_is_closed_by_its_own_marker() {
        assert_eq!(closed("a\n```rust\nx\n```\nb"), "a\n```rust\nx\n```\nb");
        assert_eq!(closed("~~~\nx"), "~~~\nx\n~~~");
        assert_eq!(closed("```x"), "```x\n```", "a one-line part");
        assert_eq!(closed("````md\n```\nx"), "````md\n```\nx\n````");
        assert_eq!(
            closed("```\n~~~\n``` not a close"),
            "```\n~~~\n``` not a close\n```"
        );
        assert_eq!(closed("plain `code` text"), "plain `code` text");
        assert_eq!(closed("p\n    ```\nx"), "p\n    ```\nx", "indented code");
        assert_eq!(closed("```a`b\nx"), "```a`b\nx", "not a fence");
        // A finding under its cap is closed too.
        let forge = FakeForge::default();
        let mut found = finding("Split\n```");
        found.evidence = "~~~\nlog".into();
        filer(&forge, Vec::new()).file(vec![found]);
        let state = forge.0.borrow();
        let issue = &state.issues[&1];
        assert_eq!(issue.title, "Huolto: Split ```");
        assert!(
            issue
                .body
                .contains("**Evidence:**\n\n~~~\nlog\n~~~\n\n**Cost:**"),
            "{}",
            issue.body
        );
    }

    #[test]
    fn the_agent_is_shown_the_newest_fifty_open_titles() {
        let open: Vec<OpenSurvey> = (0..60)
            .map(|i| OpenSurvey {
                title: format!("{PREFIX}T{i}"),
                url: format!("u{i}"),
            })
            .collect();
        let (shown, more) = open_titles(&open);
        assert_eq!((shown.len(), more), (SHOWN, 10));
        assert_eq!(shown[0], "T0");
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
    fn an_issue_names_local_paths_mentions_nobody_and_fits() {
        let forge = FakeForge::default();
        let mut found = finding(&format!(
            "Ask @bob about /nowhere/app/src{}",
            "@".repeat(300)
        ));
        found.evidence = format!("see /nowhere/home/events.jsonl {}", "@".repeat(5_000));
        found.cost = "@".repeat(5_000);
        found.why = format!("see /nowhere/app/src/run.rs {}", "@".repeat(5_000));
        found.rule = "@".repeat(5_000);
        found.spec = format!(
            "## Goal\n\n<!-- hide\n\n```rust\nfn a() {{}}\n```\n\n```text\n{}",
            "@".repeat(70_000)
        );
        filer(&forge, Vec::new()).file(vec![found]);
        let state = forge.0.borrow();
        let issue = &state.issues[&1];
        assert!(
            issue
                .title
                .starts_with("Huolto: Ask @\u{200b}bob about <repository>/src"),
            "{}",
            issue.title
        );
        assert!(issue.title.ends_with(" (cut short)"), "{}", issue.title);
        assert!(issue.title.chars().count() <= 256);
        assert!(issue.body.contains("see <factory home>/events.jsonl"));
        assert!(issue
            .body
            .starts_with("## Why\n\nsee <repository>/src/run.rs @"));
        assert!(
            !issue.body.contains("<!--"),
            "a comment can't hide the rest"
        );
        assert!(
            issue.body.contains("```rust\nfn a() {}\n```"),
            "fences render"
        );
        assert!(
            issue.body.contains(" (cut short)\n```\n\n---"),
            "the cut closes its fence"
        );
        assert!(issue.body.chars().count() < 65_536, "{}", issue.body.len());
        assert!(issue.body.ends_with("or close it."));
    }
}
