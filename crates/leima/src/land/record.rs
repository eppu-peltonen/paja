//! The record `leima land` keeps on a pull request: one comment, found again by its marker and
//! edited in place, that says what the head commit had when it merged or waited for the owner.
//! [`body`] builds its text from data; [`keep`] posts it or edits the one already there.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

use super::{Decision, Facts, Landed};
use crate::forge::{comment_id, Forge, MergeMethod};
use crate::review::Judged;
use crate::review::{short, Said};

/// The first line of the record, which no other comment starts with: how it is found again.
pub const MARKER: &str = "<!-- leima:record -->";

/// What the record is about.
pub struct Record<'a> {
    pub facts: &'a Facts,
    /// The standard's check commands; a stamp says each passed.
    pub checks: &'a [String],
    pub verdicts: &'a [Judged],
    pub decision: &'a Decision,
    pub landed: Option<Landed>,
}

/// The record's text, redacted for a public comment about the checkout `repo`, under its
/// marker.
pub fn body(record: &Record, repo: &Path) -> String {
    let text = text(record);
    format!("{MARKER}\n{}", crate::comment::public_text_in(&text, repo))
}

/// The record's text before redaction.
fn text(record: &Record) -> String {
    let facts = record.facts;
    let mut out = format!(
        "**Leima's record** of {}, by the standard at {}.\n\n",
        short(&facts.head),
        short(&facts.standard)
    );
    let vasara = if facts.stamp.as_deref() == Some(facts.standard.as_str()) {
        "passed"
    } else {
        "not passed"
    };
    let _ = writeln!(out, "Vasara: {vasara}");
    for check in record.checks {
        let _ = writeln!(out, "- `{check}`");
    }
    let _ = writeln!(out, "\nVerdicts:");
    if record.verdicts.is_empty() {
        let _ = writeln!(out, "- none");
    }
    for judged in record.verdicts {
        let verdict = &judged.verdict;
        let said = match &verdict.said {
            Said::Approve => "approve".to_string(),
            Said::Changes { what } => format!("changes: {what}"),
        };
        let counts = match &judged.reason {
            None => "counts".to_string(),
            Some(why) => format!("doesn't count: {why}"),
        };
        let _ = writeln!(
            out,
            "- session {} ({:?}), on {}: {said}; {counts}",
            verdict.session,
            verdict.maker,
            short(&verdict.commit)
        );
    }
    let yes = |given: bool| if given { "given" } else { "not given" };
    let _ = writeln!(
        out,
        "\nThe owner's approval: {}; of the boundary change: {}.\n",
        yes(facts.given.owner),
        yes(facts.given.boundary)
    );
    match (record.landed, record.decision) {
        (Some(landed), _) => {
            let _ = writeln!(out, "Merged {}.", by(landed.method));
        }
        (None, Decision::Refuse { missing, .. }) => {
            let _ = writeln!(out, "Not merged. It still needs:");
            for each in missing {
                let _ = writeln!(out, "- {} (from {})", each.what, each.by);
            }
        }
        (None, Decision::Merge) => {
            let _ = writeln!(out, "Not merged: the forge refused the merge.");
        }
    }
    out
}

/// How the record names a merge method.
pub fn by(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Squash => "by squash",
        MergeMethod::Rebase => "by rebase",
        MergeMethod::Merge => "by a merge commit",
    }
}

/// Post `body` as the record on pull request `number`, or edit the record this account already
/// wrote there: the comment's id when the forge said.
pub fn keep(forge: &dyn Forge, number: u64, body: &str) -> Result<Option<u64>> {
    let thread = forge
        .thread(number)
        .with_context(|| format!("reading #{number}'s comments to find Leima's record"))?;
    let earlier = thread
        .comments
        .iter()
        .find(|c| c.by_viewer && c.body.starts_with(MARKER))
        .and_then(|c| comment_id(&c.url));
    match earlier {
        Some(id) => forge.edit_comment(id, body).map(|()| Some(id)),
        None => forge.post_comment(number, body),
    }
}
