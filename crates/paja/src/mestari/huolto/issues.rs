//! Huolto's issues: each proposal filed as a GitHub issue titled `Huolto: <title>` and carrying
//! no label, so it shows among the repository's issues as a Huolto proposal but Jono doesn't
//! take it as work until the person adds the work label; closing it without the label declines
//! it. Its body lists the problems it cites and ends with a hidden marker of their ids, which
//! only this module writes and reads: a problem an open Huolto issue cites isn't proposed again.
//! A proposal an open Huolto issue already has, by its title, is not filed again; an open
//! `Survey: <title>` issue, as earlier surveys titled them, counts too. Only those opened by an
//! account that can write to the repository count, so a stranger can neither hold a proposal
//! back nor fill the agent's prompt.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::Context;
use serde::Serialize;

use super::propose::{Kind, Proposal};
use super::record::cites::Pending;
use super::record::Problem;
use crate::comment::public_text;
use crate::forge::{Forge, IssueState};

/// What opens a Huolto issue's title, so it reads as a Huolto proposal among the issues.
pub const PREFIX: &str = "Huolto: ";
/// What opened the title of an issue an earlier `paja survey` filed.
const OLD_PREFIX: &str = "Survey: ";
/// What opens the hidden line of a body that names the ids of the problems it cites.
const MARKER: &str = "<!-- paja-huolto-problems:";
/// The most open survey titles the agent is shown, newest first.
const SHOWN: usize = 50;
/// The most characters of the proposal's title in an issue's title, which GitHub holds to 256
/// with [`PREFIX`] and the cut's mark.
const MAX_TITLE: usize = 230;
/// The most characters of the spec in an issue's body, of its why, and of the list of problems
/// it cites: with the frame and the marker they stay under GitHub's 65,536.
const MAX_SPEC: usize = 50_000;
const MAX_PART: usize = 2_000;
const MAX_PROBLEMS: usize = 6_000;

/// What became of a proposal on the forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Filing {
    /// Filed by this run, as the issue at `url`.
    Filed { url: String },
    /// An open Huolto issue, at `url`, already has it, so it wasn't filed again.
    AlreadyOpen { url: String },
    /// Filing it failed: why. The proposal is still in the run's output.
    Failed { error: String },
}

impl Filing {
    /// The number of the issue this run filed, read from its URL; None when it filed none.
    pub(in crate::mestari) fn filed_number(&self) -> Option<u64> {
        let Filing::Filed { url } = self else {
            return None;
        };
        url.rsplit('/').next()?.parse().ok()
    }
}

/// A proposal and what became of it on the forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FiledProposal {
    #[serde(flatten)]
    pub proposal: Proposal,
    pub issue: Filing,
}

/// An open Huolto issue: its number, title and URL and the ids of the problems it cites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mestari) struct OpenSurvey {
    number: u64,
    title: String,
    url: String,
    cited: Vec<String>,
}

/// Where a run files: the forge, what it already holds and what goes in each body.
pub(in crate::mestari) struct Filer<'a> {
    pub forge: &'a dyn Forge,
    /// The open Huolto issues, as [`open`] read them before the agent ran.
    pub open: Vec<OpenSurvey>,
    /// The repository's work label, which the body tells the person to add.
    pub work_label: &'a str,
    /// The default branch's commit the run read.
    pub base: &'a str,
    /// The recorded problems a proposal may cite, which its body lists.
    pub problems: &'a [Problem],
    /// The checkout and the factory home, named in a body instead of shown.
    pub repo: &'a Path,
    pub factory_home: &'a Path,
}

/// The open Huolto issues on `forge`, newest first, then the open `Survey:` ones, of authors who
/// can write to it. An error when an author's permission can't be read, since leaving their
/// issues out would file their proposals again.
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
                number: issue.number,
                cited: cited_in(&issue.body),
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

/// The ids of the problems the `open` issues cite.
pub(in crate::mestari) fn cited(open: &[OpenSurvey]) -> HashSet<String> {
    open.iter().flat_map(|i| i.cited.iter().cloned()).collect()
}

/// Those of `pending`, proposals filed earlier and not answered yet, that the person declined:
/// not among the `open` issues, closed on `forge` and without the work label `work_label`. One
/// closed with the label was accepted, and its problems wait for its item to land.
pub(in crate::mestari) fn declined(
    forge: &dyn Forge,
    pending: Vec<&Pending>,
    open: &[OpenSurvey],
    work_label: &str,
) -> anyhow::Result<Vec<Pending>> {
    let mut declined = Vec::new();
    for proposal in pending {
        let number = proposal.number;
        if open.iter().any(|o| o.number == number) {
            continue;
        }
        let asking = || format!("reading Huolto's issue #{number}; check `gh auth status`");
        if forge.state(number).with_context(asking)? != IssueState::Closed {
            continue;
        }
        if !forge
            .thread(number)
            .with_context(asking)?
            .has_label(work_label)
        {
            declined.push(proposal.clone());
        }
    }
    Ok(declined)
}

/// The hidden line that names the `ids` a body's proposal cites.
fn marker(ids: &[String]) -> String {
    format!("{MARKER} {} -->", ids.join(" "))
}

/// The ids the last marker line of `body` names; none when it has none.
fn cited_in(body: &str) -> Vec<String> {
    let Some(line) = body.lines().rfind(|l| l.trim_start().starts_with(MARKER)) else {
        return Vec::new();
    };
    let inner = line.trim().trim_start_matches(MARKER);
    let Some(inner) = inner.strip_suffix("-->") else {
        return Vec::new();
    };
    inner.split_whitespace().map(str::to_string).collect()
}

impl Filer<'_> {
    /// File each of `proposals` that no open Huolto issue has, in order; a proposal repeated in
    /// `proposals` is filed once.
    pub(in crate::mestari) fn file(mut self, proposals: Vec<Proposal>) -> Vec<FiledProposal> {
        proposals
            .into_iter()
            .map(|proposal| {
                let issue = self.file_one(&proposal);
                FiledProposal { proposal, issue }
            })
            .collect()
    }

    fn file_one(&mut self, proposal: &Proposal) -> Filing {
        let title = proposal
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
        match self.forge.open_issue(None, &title, &self.body(proposal)) {
            Ok(url) => {
                let filed = Filing::Filed { url: url.clone() };
                self.open.push(OpenSurvey {
                    number: filed.filed_number().unwrap_or_default(),
                    title,
                    url,
                    cited: proposal.problems.clone(),
                });
                filed
            }
            Err(err) => Filing::Failed {
                error: crate::gh::clip(&format!("{err:#}")),
            },
        }
    }

    /// The issue's body: why it is worth doing, which the person decides by, then the spec, then
    /// its kind, the problems it cites, what the run read and what the person does next, and
    /// last the hidden marker of the ids it cites.
    fn body(&self, proposal: &Proposal) -> String {
        let base = &self.base[..self.base.len().min(7)];
        format!(
            "## Why\n\n{why}\n\n{spec}\n\n---\n\n\
             **Kind:** {kind}\n\n**Problems it answers:**\n\n{problems}\n\n\
             Filed by `paja huolto`, which read the default branch at {base}. It has no label, so \
             Paja doesn't build it: add the `{label}` label to have it built, or close it to \
             decline it.\n\n{marker}",
            why = closed(&self.public(&proposal.why, MAX_PART)),
            spec = closed(&self.public(&proposal.spec, MAX_SPEC)),
            kind = kind_line(proposal.kind),
            problems = self.cited(&proposal.problems),
            label = self.work_label,
            marker = marker(&proposal.problems),
        )
    }

    /// The problems `ids` names, one line each: its id, where it is and what is wrong there.
    fn cited(&self, ids: &[String]) -> String {
        let lines: Vec<String> = ids
            .iter()
            .map(|id| match self.problems.iter().find(|p| &p.id == id) {
                Some(p) => format!(
                    "- {id} at {}: {}",
                    self.public(&p.listed.locus, MAX_TITLE),
                    self.public(&p.listed.summary, MAX_TITLE)
                ),
                None => format!("- {id}"),
            })
            .collect();
        closed(&cut(&lines.join("\n"), MAX_PROBLEMS))
    }

    /// `text` made public ([`public_text`]), then cut to `max` characters.
    fn public(&self, text: &str, max: usize) -> String {
        cut(&public_text(text, self.repo, self.factory_home), max)
    }
}

/// What a proposal of `kind` does, as its issue says.
fn kind_line(kind: Kind) -> &'static str {
    match kind {
        Kind::Fix => "fix: clean up the problems below.",
        Kind::Prevent => "prevent: change the guidance that keeps producing the problems below.",
        Kind::Automate => {
            "automate: add a check that catches the problems below, so no agent \
                           needs to spot them again."
        }
        Kind::Ask => "ask: a question only you can decide, raised by the problems below.",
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
mod tests;
