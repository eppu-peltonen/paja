//! Whose issues are work. A labelled issue is work only when its author can write to the
//! repository (`authors = writers`, the default in `.paja/queue`): the label says a maintainer
//! read the issue once, and its author can edit the title and text at any time after. What a
//! sync lists goes through [`Admission`], and a run asks [`still_work`] before its builder
//! starts and before it lands. An outside account's text becomes work only through `paja work
//! draft --from`, which treats it as data and has the person file the spec it drafts.

use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;

use super::claims::Writers;
use super::rules::Authors;
use super::{Issue, Labels, Priority, QueueRules, WorkItem, FETCH_LIMIT};
use crate::forge::{Forge, GhForge, OpenIssue};
use crate::home::Home;

/// Whether a labelled issue is work: from its author's login (None for a deleted account), the
/// forge's answer whether that account can write to the repository (None when it couldn't
/// say), and `.paja/queue`'s `authors` setting. An answer that can't be read is a no.
pub fn is_work(author: Option<&str>, writes: Option<bool>, authors: Authors) -> bool {
    match authors {
        Authors::Anyone => true,
        Authors::Writers => author.is_some() && writes == Some(true),
    }
}

/// A labelled issue a sync left out of the queue because its author can't write to the
/// repository, and what the person can do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotTrusted {
    pub number: u64,
    /// The author's login; empty for a deleted account.
    pub author: String,
    /// The command that turns the issue's text into a spec the person files.
    pub fix: String,
}

impl NotTrusted {
    fn new(number: u64, author: Option<&str>) -> Self {
        NotTrusted {
            number,
            author: author.unwrap_or_default().to_string(),
            fix: format!("paja work draft --from {number}"),
        }
    }
}

/// Which listed issues are work, asking the forge once per author, and the ones left out.
pub(super) struct Admission<'f> {
    writers: Writers<'f>,
    authors: Authors,
    pub(super) not_trusted: Vec<NotTrusted>,
}

impl<'f> Admission<'f> {
    pub(super) fn new(forge: &'f dyn Forge, authors: Authors) -> Self {
        Admission {
            writers: Writers::of(forge),
            authors,
            not_trusted: Vec::new(),
        }
    }

    /// Whether `issue` is work. One that isn't is noted, once however often it is listed.
    fn admits(&mut self, issue: &OpenIssue) -> bool {
        let author = issue.author_login();
        // `anyone` asks the forge nothing.
        let writes = match (self.authors, author) {
            (Authors::Writers, Some(login)) => self.writers.can_write(login),
            _ => None,
        };
        if is_work(author, writes, self.authors) {
            return true;
        }
        if !self.left_out(issue.number) {
            self.not_trusted.push(NotTrusted::new(issue.number, author));
        }
        false
    }

    /// Whether issue `number` was listed and left out.
    pub(super) fn left_out(&self, number: u64) -> bool {
        self.not_trusted.iter().any(|n| n.number == number)
    }
}

/// The open issues with `label` that `admission` takes as work, as items of `priority`, each
/// with the labels it carries. As many as [`FETCH_LIMIT`] listed is an error, work or not: a
/// full page may be cut short, and closing what is missing would drop real work.
pub(super) fn fetch_issues(
    forge: &dyn Forge,
    label: &str,
    priority: Priority,
    admission: &mut Admission,
) -> Result<Vec<(Issue, Vec<String>)>> {
    let listed = forge.open_issues(label, FETCH_LIMIT)?;
    if listed.len() >= FETCH_LIMIT {
        bail!(
            "{FETCH_LIMIT} or more open issues are labelled `{label}`, more than one sync reads; \
             close or unlabel some, then rerun"
        );
    }
    Ok(listed
        .into_iter()
        .filter(|issue| admission.admits(issue))
        .map(|i: OpenIssue| {
            let labels = i.labels.into_iter().map(|l| l.name).collect();
            let (number, title, body, url) = (i.number, i.title, i.body, i.url);
            let issue = Issue {
                number,
                title,
                body,
                url,
                priority,
            };
            (issue, labels)
        })
        .collect())
}

/// Why `item` is no longer the work its run started from, or None. Its issue, as the forge
/// lists it under `label`, has an author `authors` doesn't admit, or another title or text. An
/// issue the listing doesn't hold (closed, or its label taken off) is left to the next sync:
/// the run goes on with the text it started from.
pub(super) fn changed_from(
    forge: &dyn Forge,
    label: &str,
    authors: Authors,
    item: &WorkItem,
) -> Result<Option<String>> {
    let n = item.number;
    let listed = forge.open_issues(label, FETCH_LIMIT)?;
    let Some(issue) = listed.into_iter().find(|issue| issue.number == n) else {
        return Ok(None);
    };
    if !Admission::new(forge, authors).admits(&issue) {
        let who = issue.author_login().unwrap_or("a deleted account");
        return Ok(Some(format!(
            "issue #{n} was opened by {who}, who can't write to the repository (or GitHub \
             couldn't say), so it is no longer work and Paja stopped before going on with it. If \
             you trust its text, run `paja work draft --from {n}` and file the spec it drafts"
        )));
    }
    if (issue.title.as_str(), issue.body.as_str()) != (item.title.as_str(), item.body.as_str()) {
        return Ok(Some(format!(
            "issue #{n}'s title or text changed since this run started, so Paja stopped rather \
             than go on from text the issue no longer has. Answer when the issue says what you \
             want built; the next run builds from its text then"
        )));
    }
    Ok(None)
}

/// [`changed_from`] for `item` of the checkout `checkout`, with the labels and the `authors`
/// setting on its default branch. Mestari asks it before the builder starts and before
/// landing. An error is a forge or a default branch that couldn't be read.
pub fn still_work(home: &Home, checkout: &Path, item: &WorkItem) -> Result<Option<String>> {
    let ok = crate::ahjo::untampered(home, checkout)?;
    let labels = Labels::of_default_branch(&ok)?;
    let rules = QueueRules::of_default_branch(&ok)?;
    let label = match item.priority {
        Priority::Work => &labels.work,
        Priority::FollowUp => &labels.follow_up,
    };
    changed_from(&GhForge::new(home, &ok), label, rules.authors, item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_labelled_issue_is_work_when_its_author_can_write_or_anyone_may() {
        let writers = Authors::Writers;
        assert!(is_work(Some("ada"), Some(true), writers));
        assert!(!is_work(Some("mallory"), Some(false), writers));
        // An answer that can't be read is a no, and so is a deleted account.
        assert!(!is_work(Some("ada"), None, writers));
        assert!(!is_work(None, Some(true), writers));
        // `authors = anyone` takes every labelled issue, whatever the forge says.
        for (author, writes) in [
            (Some("mallory"), Some(false)),
            (Some("ada"), None),
            (None, None),
        ] {
            assert!(is_work(author, writes, Authors::Anyone));
        }
    }
}
