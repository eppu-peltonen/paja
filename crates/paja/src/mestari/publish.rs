//! Publishing an item's run record ([`super::record`]) as one comment on its pull request, or on
//! its issue when it is parked before any pull request exists. Mestari keeps that one comment up
//! to date: it finds it again by a hidden marker and by its author, the account `gh` is signed
//! in as, and edits it instead of posting another.
//!
//! What is published is redacted as every public comment is ([`redact_for_comment`]) and cut,
//! oldest rounds first, to fit GitHub's comment limit. `record = off` in `.paja/open` on the
//! default branch turns publishing off. A failed `gh` call is recorded and said on stderr, and
//! never stops a round, an escalation or a landing.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::{body_file, progress, record, redact_for_comment, OpenFile, OPEN_FILE};
use crate::comment::GITHUB_COMMENT_CHARS;
use crate::jono::{self, WorkItem};
use crate::{gh::run as run_gh, home::Home};

/// The run record was posted or edited: `{repo, number, target, url}`, `target` `pr` or
/// `issue`, `url` the comment's.
pub const EV_RECORD_POSTED: &str = "record.posted";
/// Publishing the run record failed: `{repo, number, target, error}`, the error redacted. The
/// run went on.
pub const EV_RECORD_FAILED: &str = "record.failed";

/// The most of a `gh` error `record.failed` keeps.
const ERROR_CHARS: usize = 2_000;

/// The hidden line a record comment starts with, naming the item. Added after redaction,
/// which breaks `<!--`.
pub fn marker(number: u64) -> String {
    format!("<!-- paja-run-record #{number} -->")
}

/// Item `number`'s run record as it is published: the Markdown, redacted and cut to fit a
/// GitHub comment with its marker, without the marker. `checkout` is a checkout of `repo`
/// (`owner/name`), whose path is redacted.
pub fn published(home: &Home, checkout: &Path, repo: &str, number: u64) -> Result<String> {
    let record = record::record(home, repo, number)?;
    Ok(fit(&record.markdown, checkout, home.root(), number))
}

/// Item `number`'s run record (`paja work record`), with `published`: the Markdown as it is
/// published on GitHub (see [`published`]), which Paja Desk shows. The CLI and the MCP tool
/// return this.
pub fn shown(home: &Home, checkout: &Path, repo: &str, number: u64) -> Result<Value> {
    let record = record::record(home, repo, number)?;
    let published = fit(&record.markdown, checkout, home.root(), number);
    let mut value = serde_json::to_value(&record)?;
    value["published"] = json!(published);
    Ok(value)
}

/// Publish the record on the pull request `pr`, which `land` just opened, reused or merged.
/// Returns the comment's URL, or None when publishing is off or failed.
pub(super) fn on_pr(home: &Home, repo: &Path, item: &WorkItem, pr: &str) -> Option<String> {
    publish(home, repo, item, Some(pr))
}

/// The comment link an earlier round put in the pull request's body, for a round whose
/// publishing just failed: the latest `record.posted` URL for the item on a pull request, only
/// when the latest `record.*` event of the item is a failure. With `record = off` nothing is
/// recorded, so no link is kept.
pub(super) fn kept_link(home: &Home, item: &WorkItem) -> Option<String> {
    let events = home.events().read_all().ok()?;
    link_in(jono::item_events(&events, &item.repo, item.number))
}

fn link_in<'a>(events: impl Iterator<Item = &'a crate::events::Event>) -> Option<String> {
    let mut url = None;
    let mut failed = false;
    for event in events {
        match event.kind.as_str() {
            EV_RECORD_POSTED if event.data["target"] == "pr" => {
                url = event.data["url"].as_str().map(str::to_string);
                failed = false;
            }
            EV_RECORD_POSTED => failed = false,
            EV_RECORD_FAILED => failed = true,
            // An earlier pull request's comment is not this one's.
            super::EV_LANDED | jono::EV_REOPENED => {
                url = None;
                failed = false;
            }
            _ => {}
        }
    }
    url.filter(|_| failed)
}

/// Publish the record of an item just parked (escalated): on its pull request once one exists,
/// else on its issue.
pub(super) fn parked(home: &Home, repo: &Path, item: &WorkItem) {
    let _ = publish(home, repo, item, None);
}

/// Where a record goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Pr,
    Issue,
}

impl Target {
    fn as_str(self) -> &'static str {
        match self {
            Target::Pr => "pr",
            Target::Issue => "issue",
        }
    }
}

fn publish(home: &Home, repo: &Path, item: &WorkItem, pr: Option<&str>) -> Option<String> {
    // Without a pull request named, the target is only known from the record.
    let mut target = if pr.is_some() {
        Target::Pr
    } else {
        Target::Issue
    };
    let posted = (|| -> Result<Option<String>> {
        if !enabled(home, repo)? {
            return Ok(None);
        }
        let record = record::record(home, &item.repo, item.number)?;
        let pr = pr.map(str::to_string).or(current_pr(home, item)?);
        let number = match &pr {
            Some(url) => {
                target = Target::Pr;
                pr_number(url).with_context(|| {
                    format!(
                        "{url} doesn't end in a pull request number, so the record has no place"
                    )
                })?
            }
            None => item.number,
        };
        let body = format!(
            "{}\n{}",
            marker(item.number),
            fit(&record.markdown, repo, home.root(), item.number)
        );
        let login = signed_in(repo)?;
        let comments = run_gh(
            repo,
            &[
                "api",
                &format!("repos/{{owner}}/{{repo}}/issues/{number}/comments"),
                "--paginate",
                "--jq",
                ".[] | [.id, .user.login, ((.body // \"\") | .[0:200])] | @json",
            ],
        )
        .context("listing the comments to find the run record's")?;
        let found = mine(&comments, &marker(item.number), &login);
        let file = body_file(&home.tmp(), &format!("record-{}", item.number), &body)?;
        let field = format!("body=@{}", file.to_string_lossy());
        let written = match found {
            Some(id) => run_gh(
                repo,
                &[
                    "api",
                    "-X",
                    "PATCH",
                    &format!("repos/{{owner}}/{{repo}}/issues/comments/{id}"),
                    "-F",
                    &field,
                    "--jq",
                    ".html_url",
                ],
            ),
            None => run_gh(
                repo,
                &[
                    "api",
                    "-X",
                    "POST",
                    &format!("repos/{{owner}}/{{repo}}/issues/{number}/comments"),
                    "-F",
                    &field,
                    "--jq",
                    ".html_url",
                ],
            ),
        };
        let _ = std::fs::remove_file(&file);
        let url = written?.trim().to_string();
        if url.is_empty() {
            bail!("gh named no URL for the run record's comment");
        }
        Ok(Some(url))
    })();
    match posted {
        Ok(Some(url)) => {
            let _ = super::record(
                home,
                EV_RECORD_POSTED,
                json!({
                    "repo": item.repo, "number": item.number, "target": target.as_str(),
                    "url": url,
                }),
            );
            Some(url)
        }
        Ok(None) => None,
        Err(err) => {
            failed(home, repo, item, target, &err);
            None
        }
    }
}

/// Record and say that publishing item's record on `target` failed. The run goes on.
fn failed(home: &Home, repo: &Path, item: &WorkItem, target: Target, err: &anyhow::Error) {
    let error = redact_for_comment(&format!("{err:#}"), repo, home.root(), ERROR_CHARS);
    let _ = super::record(
        home,
        EV_RECORD_FAILED,
        json!({
            "repo": item.repo, "number": item.number, "target": target.as_str(),
            "error": error,
        }),
    );
    let place = match target {
        Target::Pr => "its pull request",
        Target::Issue => "the issue",
    };
    progress(&format!(
        "couldn't publish #{}'s run record on {place}, so `paja --json work record {}` has it in `markdown`; the run \
         goes on: {error}",
        item.number, item.number
    ));
}

/// [`failed`], for the pull request body's link to the record, which `land` writes.
pub(super) fn link_failed(home: &Home, repo: &Path, item: &WorkItem, err: &anyhow::Error) {
    let err = anyhow::anyhow!("linking the run record from the pull request's body: {err:#}");
    failed(home, repo, item, Target::Pr, &err);
}

/// Whether `.paja/open` on the default branch leaves publishing on. Read from the default
/// branch only, never from the branch under review.
fn enabled(home: &Home, repo: &Path) -> Result<bool> {
    let ok = crate::ahjo::untampered(home, repo)?;
    let text = crate::ahjo::show_on_default_branch(&ok, OPEN_FILE)?;
    Ok(OpenFile::parse_on(&text.unwrap_or_default(), "the default branch")?.record)
}

/// The account `gh` is signed in as, asked once per process.
fn signed_in(repo: &Path) -> Result<String> {
    static LOGIN: OnceLock<String> = OnceLock::new();
    if let Some(login) = LOGIN.get() {
        return Ok(login.clone());
    }
    let login = run_gh(repo, &["api", "user", "--jq", ".login"])
        .context("asking gh which account it is signed in as")?;
    let login = login.trim().to_string();
    if login.is_empty() {
        bail!("`gh api user` named no account; run `gh auth status`");
    }
    Ok(LOGIN.get_or_init(|| login).clone())
}

/// The id of the record comment among `comments` (one JSON `[id, author, start of body]` per
/// line) that starts with `marker` and that `login` wrote. A comment someone else wrote is
/// never Paja's, whatever it starts with.
fn mine(comments: &str, marker: &str, login: &str) -> Option<u64> {
    comments
        .lines()
        .filter_map(|line| serde_json::from_str::<(u64, Option<String>, String)>(line).ok())
        .find(|(_, author, head)| {
            author.as_deref() == Some(login) && head.trim_start().starts_with(marker)
        })
        .map(|(id, ..)| id)
}

/// The pull request the item's current run opened or reused: the latest `run.step` naming one,
/// forgotten once that pull request landed or the item was reopened, so a reopened item parked
/// before its new run opens a pull request goes on its issue, not on the merged one.
fn current_pr(home: &Home, item: &WorkItem) -> Result<Option<String>> {
    let events = home.events().read_all()?;
    Ok(pr_of(jono::item_events(&events, &item.repo, item.number)))
}

fn pr_of<'a>(events: impl Iterator<Item = &'a crate::events::Event>) -> Option<String> {
    let mut pr = None;
    for event in events {
        match event.kind.as_str() {
            super::EV_STEP => {
                if let Some(url) = event.data["pr"].as_str() {
                    pr = Some(url.to_string());
                }
            }
            super::EV_LANDED | jono::EV_REOPENED => pr = None,
            _ => {}
        }
    }
    pr
}

/// The number at the end of a pull request URL (`.../pull/12`).
fn pr_number(url: &str) -> Option<u64> {
    url.trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|n| n.parse().ok())
}

/// One part of the record's Markdown under `## Rounds`.
#[derive(Debug, Clone)]
enum Part {
    /// Text that is not a round: a run's heading, or a line that no run started.
    Other { run: usize, text: String },
    /// A round of run `run` (counted from 1).
    Round {
        run: usize,
        round: Option<u32>,
        text: String,
    },
}

/// The record's Markdown, split so rounds can be cut: what comes before them, the parts under
/// `## Rounds`, and what comes after.
#[derive(Debug, Clone, Default)]
struct Split {
    head: String,
    parts: Vec<Part>,
    tail: String,
}

/// Split `markdown` at the record's own headings (`## Rounds`, `### Run`, `#### Round`). Text
/// from outside (a spec, an account) is quoted with `> `, so no line of it starts one.
fn split(markdown: &str) -> Split {
    let lines: Vec<&str> = markdown.split_inclusive('\n').collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == "## Rounds") else {
        return Split {
            head: markdown.to_string(),
            ..Split::default()
        };
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("## "))
        .map_or(lines.len(), |i| start + 1 + i);
    let mut parts: Vec<Part> = Vec::new();
    let mut run = 0;
    for line in &lines[start + 1..end] {
        if line.starts_with("### Run ") {
            run += 1;
            parts.push(Part::Other {
                run,
                text: line.to_string(),
            });
        } else if let Some(rest) = line.strip_prefix("#### Round ") {
            let round = rest
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok());
            parts.push(Part::Round {
                run,
                round,
                text: line.to_string(),
            });
        } else {
            match parts.last_mut() {
                Some(Part::Other { text, .. } | Part::Round { text, .. }) => text.push_str(line),
                None => parts.push(Part::Other {
                    run,
                    text: line.to_string(),
                }),
            }
        }
    }
    Split {
        head: lines[..=start].concat(),
        parts,
        tail: lines[end..].concat(),
    }
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// `markdown` redacted for a public comment, with `repo` named `<repository>`, and cut so that,
/// with [`marker`] and a line break before it, it fits GitHub's comment limit. Each part is
/// redacted whole; the cutting is done here: the oldest rounds go first, a line in their place
/// says which, and when even the newest round alone is too long only its last part is kept.
fn fit(markdown: &str, repo: &Path, factory_home: &Path, number: u64) -> String {
    let budget = GITHUB_COMMENT_CHARS - chars(&marker(number)) - 1;
    let redact = |text: &str| redact_for_comment(text, repo, factory_home, usize::MAX);
    let mut split = split(markdown);
    split.head = redact(&split.head);
    split.tail = redact(&split.tail);
    for part in &mut split.parts {
        match part {
            Part::Other { text, .. } | Part::Round { text, .. } => *text = redact(text),
        }
    }
    fit_split(&split, budget, number)
}

/// [`fit`] on parts already redacted, within `budget` characters.
fn fit_split(split: &Split, budget: usize, number: u64) -> String {
    let rounds = split
        .parts
        .iter()
        .filter(|p| matches!(p, Part::Round { .. }))
        .count();
    // Drop the oldest rounds, one at a time, until it fits; the newest stays.
    for dropped in 0..rounds.max(1) {
        let text = assemble(split, dropped, None, number);
        if chars(&text) <= budget {
            return text;
        }
    }
    // Only the newest round is left and still too long: keep its last part.
    if rounds > 0 {
        let without = assemble(split, rounds - 1, Some(""), number);
        if let Some(room) = budget.checked_sub(chars(&without)) {
            let Some(Part::Round { text, .. }) = split
                .parts
                .iter()
                .rev()
                .find(|p| matches!(p, Part::Round { .. }))
            else {
                unreachable!("rounds counted one");
            };
            let last = last_part(text, room);
            let fitted = assemble(split, rounds - 1, Some(&last), number);
            if chars(&fitted) <= budget {
                return fitted;
            }
        }
    }
    // Even without rounds it is too long (a very long spec): keep its start.
    let note = format!(
        "\n\n(The record was cut short to fit GitHub's comment limit; `paja --json \
         work record {number}` has it all in `markdown`.)\n"
    );
    let text = assemble(split, rounds, None, number);
    let kept: String = text.chars().take(budget - chars(&note)).collect();
    // Cut mid-line, the last line could open a code fence; ending on a line break keeps it
    // whole or leaves it out.
    let kept = match kept.rfind('\n') {
        Some(at) => &kept[..at],
        None => "",
    };
    format!("{kept}{note}")
}

/// The last part of `text` that fits `room` characters, starting at a line, so a cut can't
/// make a line that opens a code fence.
fn last_part(text: &str, room: usize) -> String {
    let count = chars(text);
    if count <= room {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - room).collect();
    match tail.find('\n') {
        Some(at) => tail[at + 1..].to_string(),
        None => String::new(),
    }
}

/// The record with its `dropped` oldest rounds left out and a line saying so. With `partial`,
/// the newest round (which is then the only one kept) is that last part of itself.
fn assemble(split: &Split, dropped: usize, partial: Option<&str>, number: u64) -> String {
    let mut gone: Vec<(usize, Option<u32>)> = Vec::new();
    let mut kept: Vec<&Part> = Vec::new();
    let mut seen = 0;
    for part in &split.parts {
        if let Part::Round { run, round, .. } = part {
            seen += 1;
            if seen <= dropped {
                gone.push((*run, *round));
                continue;
            }
        }
        kept.push(part);
    }
    // A run's heading goes with its rounds once all of them are cut.
    let has_rounds = |run: usize| {
        kept.iter()
            .any(|p| matches!(p, Part::Round { run: r, .. } if *r == run))
    };
    let runs = split
        .parts
        .iter()
        .map(|p| match p {
            Part::Other { run, .. } | Part::Round { run, .. } => *run,
        })
        .max()
        .unwrap_or(0);
    let mut out = split.head.clone();
    let newest = kept
        .iter()
        .rev()
        .find_map(|p| match p {
            Part::Round { run, round, .. } => Some((*run, *round)),
            Part::Other { .. } => None,
        })
        .filter(|_| partial.is_some());
    if let Some(note) = cut_note(&gone, newest, runs, number) {
        out.push_str(&format!("\n{note}\n"));
    }
    for part in &kept {
        match part {
            Part::Other { run, text } => {
                let cut_run = gone.iter().any(|(r, _)| r == run);
                if !cut_run || has_rounds(*run) {
                    out.push_str(text);
                }
            }
            Part::Round { text, .. } => match (partial, newest) {
                (Some(last), Some(_)) => {
                    // The heading stays, so the reader knows which round this is.
                    let heading = text.split_inclusive('\n').next().unwrap_or("");
                    out.push_str(heading);
                    out.push_str("\n…\n");
                    out.push_str(last);
                }
                _ => out.push_str(text),
            },
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&split.tail);
    out
}

/// The line that says which rounds were cut, and which round shows only its last part.
fn cut_note(
    gone: &[(usize, Option<u32>)],
    partial: Option<(usize, Option<u32>)>,
    runs: usize,
    number: u64,
) -> Option<String> {
    if gone.is_empty() && partial.is_none() {
        return None;
    }
    let limit = "to fit GitHub's comment limit";
    let all = format!("`paja --json work record {number}` has the whole record in `markdown`");
    let text = match (gone.is_empty(), partial) {
        (false, None) => {
            let verb = if gone.len() == 1 { "was" } else { "were" };
            format!("{} {verb} cut {limit}; {all}.", rounds_named(gone, runs))
        }
        (false, Some(last)) => {
            let verb = if gone.len() == 1 { "was" } else { "were" };
            format!(
                "{} {verb} cut and only the last part of {} is shown, {limit}; {all}.",
                rounds_named(gone, runs),
                rounds_named(&[last], runs).to_lowercase()
            )
        }
        (true, Some(last)) => format!(
            "Only the last part of {} is shown, {limit}; {all}.",
            rounds_named(&[last], runs).to_lowercase()
        ),
        (true, None) => return None,
    };
    Some(text)
}

/// `Rounds 1–3`, or with more than one run `Run 1's rounds 1–5 and run 2's round 1`.
fn rounds_named(rounds: &[(usize, Option<u32>)], runs: usize) -> String {
    let mut by_run: Vec<(usize, Vec<Option<u32>>)> = Vec::new();
    for (run, round) in rounds {
        match by_run.last_mut() {
            Some((r, list)) if r == run => list.push(*round),
            _ => by_run.push((*run, vec![*round])),
        }
    }
    let shown = |n: &Option<u32>| n.map_or("?".to_string(), |n| n.to_string());
    let named: Vec<String> = by_run
        .iter()
        .map(|(run, list)| {
            let what = match list.as_slice() {
                [one] => format!("round {}", shown(one)),
                [first, .., last] => format!("rounds {}–{}", shown(first), shown(last)),
                [] => String::new(),
            };
            if runs > 1 {
                format!("run {run}'s {what}")
            } else {
                what
            }
        })
        .collect();
    let joined = match named.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => joined,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A token-shaped string, built at run time so no literal looks like one.
    fn token() -> String {
        ["gh", "p_", &"a1B2c3D4e5".repeat(4)].concat()
    }

    fn record_markdown(rounds: &[(usize, u32, String)]) -> String {
        let mut out = String::from(
            "# Run record: #7 A thing\n\nacme/app · status: active · https://example.com/7\n\n\
             ## Spec\n\n> Please.\n\n## Plan\n\nNo plan: the item ran without a factory.\n\n\
             ## Rounds\n",
        );
        let mut run = 0;
        for (r, round, body) in rounds {
            if *r != run {
                run = *r;
                out.push_str(&format!("\n### Run {run}\n"));
            }
            out.push_str(&format!("\n#### Round {round}: changes\n\n{body}\n"));
        }
        out.push_str("\n## Landing\n\nNot landed.\n\n## Spent\n\n- Total: 0 steps\n");
        out
    }

    #[test]
    fn a_comment_with_the_marker_by_another_account_is_never_edited() {
        let marker = marker(7);
        let comments = [
            json!([1, "mallory", format!("{marker}\nfake")]).to_string(),
            json!([2, "paja-bot", "<!-- paja-run-record #70 -->\nother item"]).to_string(),
            json!([3, null, format!("{marker}\nghost")]).to_string(),
        ]
        .join("\n");
        assert_eq!(mine(&comments, &marker, "paja-bot"), None);
        let with_own = format!(
            "{comments}\n{}",
            json!([4, "paja-bot", format!("{marker}\nmine")])
        );
        assert_eq!(mine(&with_own, &marker, "paja-bot"), Some(4));
        // The other account's comment is still never chosen, even for it under another login.
        assert_eq!(mine(&with_own, &marker, "someone"), None);
        assert_eq!(mine("not json\n", &marker, "paja-bot"), None);
    }

    #[test]
    fn a_reopened_items_record_does_not_go_on_the_pull_request_an_earlier_run_merged() {
        use crate::events::Event;
        let ev = |seq: u64, kind: &str, data: Value| Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: kind.to_string(),
            data,
        };
        let pr = "https://github.com/acme/app/pull/9";
        let mut events = vec![
            ev(1, super::super::EV_STARTED, json!({"number": 7})),
            ev(2, super::super::EV_STEP, json!({"number": 7, "pr": pr})),
        ];
        assert_eq!(pr_of(events.iter()).as_deref(), Some(pr));
        events.push(ev(
            3,
            super::super::EV_LANDED,
            json!({"number": 7, "pr": pr}),
        ));
        events.push(ev(4, jono::EV_REOPENED, json!({"number": 7})));
        events.push(ev(5, super::super::EV_STARTED, json!({"number": 7})));
        assert_eq!(pr_of(events.iter()), None);
        // Its new run opens one: that is where the record goes.
        let new = "https://github.com/acme/app/pull/12";
        events.push(ev(
            6,
            super::super::EV_STEP,
            json!({"number": 7, "pr": new}),
        ));
        assert_eq!(pr_of(events.iter()).as_deref(), Some(new));
    }

    #[test]
    fn a_kept_link_is_the_current_pull_requests_and_only_after_a_failure() {
        use crate::events::Event;
        let ev = |seq: u64, kind: &str, data: Value| Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: kind.to_string(),
            data,
        };
        let posted = |seq, url: &str| {
            ev(
                seq,
                EV_RECORD_POSTED,
                json!({"number": 7, "target": "pr", "url": url}),
            )
        };
        let failed = |seq| ev(seq, EV_RECORD_FAILED, json!({"number": 7, "target": "pr"}));
        let mut events = vec![posted(1, "https://example.com/c/1")];
        assert_eq!(link_in(events.iter()), None, "nothing failed");
        events.push(failed(2));
        assert_eq!(
            link_in(events.iter()).as_deref(),
            Some("https://example.com/c/1")
        );
        // Landed and reopened: the old pull request's comment is not the new one's.
        events.push(ev(3, super::super::EV_LANDED, json!({"number": 7})));
        events.push(ev(4, jono::EV_REOPENED, json!({"number": 7})));
        events.push(failed(5));
        assert_eq!(link_in(events.iter()), None);
    }

    #[test]
    fn a_pull_requests_number_is_read_from_its_url() {
        assert_eq!(pr_number("https://github.com/acme/app/pull/12"), Some(12));
        assert_eq!(
            pr_number("https://github.com/acme/app/pull/12/\n"),
            Some(12)
        );
        assert_eq!(pr_number("https://github.com/acme/app/pulls"), None);
    }

    #[test]
    fn a_short_record_is_published_whole_and_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let (repo, home) = (dir.path().join("app"), dir.path().join("home"));
        let token = token();
        let body = format!(
            "> Read {}/src/a.rs and {}/envs/x with {token}; ask @bob.\n> ```\n> rm -rf\n",
            repo.display(),
            home.display()
        );
        let markdown = record_markdown(&[(1, 1, body)]);
        let text = fit(&markdown, &repo, &home, 7);
        assert!(!text.contains(&token), "{text}");
        assert!(text.contains("<redacted>"), "{text}");
        assert!(!text.contains(&repo.display().to_string()), "{text}");
        assert!(!text.contains(&home.display().to_string()), "{text}");
        assert!(text.contains("<factory home>"), "{text}");
        assert!(text.contains("@\u{200b}bob"), "{text}");
        assert!(!text.lines().any(|l| l.trim_start().starts_with("```")));
        assert!(!text.contains("were cut"), "{text}");
        assert!(text.contains("#### Round 1: changes"), "{text}");
        assert!(!text.contains("<!--"), "{text}");
    }

    #[test]
    fn a_record_past_the_limit_keeps_its_newest_rounds_and_says_which_went() {
        let big = |c: char| format!("> {}", c.to_string().repeat(20_000));
        let markdown = record_markdown(&[
            (1, 1, big('a')),
            (1, 2, big('b')),
            (1, 3, big('c')),
            (1, 4, big('d')),
            (1, 5, big('e')),
        ]);
        let text = fit(
            &markdown,
            Path::new("/nowhere/app"),
            Path::new("/nowhere/h"),
            7,
        );
        let comment = format!("{}\n{text}", marker(7));
        assert!(
            chars(&comment) <= GITHUB_COMMENT_CHARS,
            "{}",
            chars(&comment)
        );
        assert!(
            text.contains(
                "Rounds 1–2 were cut to fit GitHub's comment limit; `paja --json work record 7` has \
                 the whole record in `markdown`."
            ),
            "{}",
            &text[..2000]
        );
        for kept in ["#### Round 3", "#### Round 4", "#### Round 5"] {
            assert!(text.contains(kept), "{kept}");
        }
        assert!(!text.contains("#### Round 1") && !text.contains("#### Round 2"));
        assert!(text.contains("## Landing") && text.contains("## Spec"));
        // The note sits where the cut rounds were.
        let note = text.find("Rounds 1–2 were cut").unwrap();
        assert!(text.find("## Rounds").unwrap() < note);
        assert!(note < text.find("#### Round 3").unwrap());
    }

    #[test]
    fn rounds_cut_across_runs_name_each_run() {
        let big = |c: char| format!("> {}", c.to_string().repeat(40_000));
        let markdown = record_markdown(&[(1, 1, big('a')), (1, 2, big('b')), (2, 2, big('c'))]);
        let text = fit(
            &markdown,
            Path::new("/nowhere/app"),
            Path::new("/nowhere/h"),
            7,
        );
        assert!(
            text.contains("Run 1's rounds 1–2 were cut"),
            "{}",
            &text[..1500]
        );
        // Run 1 lost all its rounds, so its heading went too; run 2's stays.
        assert!(!text.contains("### Run 1"));
        assert!(text.contains("### Run 2"));
        assert!(text.contains("#### Round 2"));
    }

    #[test]
    fn a_newest_round_too_long_alone_keeps_its_last_part() {
        let mut long = String::new();
        for i in 0..20_000 {
            long.push_str(&format!("> line {i}\n"));
        }
        let markdown = record_markdown(&[(1, 1, "> short".to_string()), (1, 2, long)]);
        let text = fit(
            &markdown,
            Path::new("/nowhere/app"),
            Path::new("/nowhere/h"),
            7,
        );
        assert!(chars(&text) + chars(&marker(7)) < GITHUB_COMMENT_CHARS);
        assert!(
            text.contains(
                "Round 1 was cut and only the last part of round 2 is shown, to fit GitHub's \
                 comment limit"
            ),
            "{}",
            &text[..1500]
        );
        assert!(text.contains("#### Round 2: changes\n\n…\n"));
        assert!(text.contains("> line 19999\n"));
        assert!(!text.contains("> line 0\n"));
        assert!(text.contains("## Landing"));
    }

    #[test]
    fn a_record_too_long_without_rounds_is_cut_and_says_so() {
        let spec = format!("> {}\n", "s".repeat(70_000));
        let markdown = record_markdown(&[]).replace("> Please.\n", &spec);
        let text = fit(
            &markdown,
            Path::new("/nowhere/app"),
            Path::new("/nowhere/h"),
            7,
        );
        assert!(chars(&text) + chars(&marker(7)) < GITHUB_COMMENT_CHARS);
        assert!(
            text.ends_with("`paja --json work record 7` has it all in `markdown`.)\n"),
            "{text}"
        );
    }
}
