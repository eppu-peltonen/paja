//! The text `paja settings`, `paja work sync`, `paja work list`, `paja work show`, `paja work
//! discuss`, `paja triage`, `paja huolto`, `paja survey`, `paja run` and `paja run --check` print
//! without `--json`, and an idle `paja run --every` pass's triage or survey.

use serde_json::Value;

use crate::jono::{self, SyncReport, WorkItem};
use crate::mestari::{
    format_utc, ready, AxisRecord, AxisRun, Discussion, FiledProposal, Filing, Huolto,
    HuoltoStatus, IdleWork, Ran, RunReport, Survey, TriageReport, Verdict,
};
use crate::settings::Report;

/// `paja work sync`: what changed in the queue, the environments freed and kept, and each
/// labelled issue left out with what to do.
pub fn sync(report: &SyncReport) -> String {
    let mut text = format!(
        "imported {:?}, changed {:?}, closed {:?}, reopened {:?}",
        report.imported, report.changed, report.closed, report.reopened
    );
    for renamed in &report.renamed {
        let (from, to) = (&renamed.from, &renamed.to);
        text.push_str(&format!(
            "\n{from} is {to} now: its items and settings carry over"
        ));
    }
    if !report.freed.is_empty() {
        text.push_str(&format!("\nfreed {}", report.freed.join(", ")));
    }
    for kept in &report.kept {
        text.push_str(&format!("\nkept {}: {}", kept.env, kept.why));
    }
    for skipped in &report.not_trusted {
        let author = match skipped.author.as_str() {
            "" => "a deleted account",
            login => login,
        };
        text.push_str(&format!(
            "\nnot work: #{} by {author}, who can't write to the repository; if you trust it, \
             run `{}`",
            skipped.number, skipped.fix
        ));
    }
    text
}

/// One work item, as `paja work list` and `paja work show` print it: its line, then what it waits
/// for and what the person can do about it.
pub fn item(item: &WorkItem) -> String {
    let mut line = format!(
        "#{}\t{}{}\t{}",
        item.number,
        item.status.as_str(),
        if item.open { "" } else { " (issue closed)" },
        item.title
    );
    if let Some(note) = &item.note {
        line.push_str(&format!("\n  note: {note}"));
    }
    if item.status == jono::Status::Waiting {
        line.push_str(&format!(
            "\n  queue again: paja work set {} queued",
            item.number
        ));
    }
    if let (Some(claim), true) = (&item.claim, item.status != jono::Status::Landed) {
        if claim.factory == jono::WAITING_HOLDER {
            line.push_str("\n  set waiting from another machine (its issue has the waiting label)");
        } else {
            line.push_str(&format!("\n  claimed by factory {}", claim.factory));
        }
        if let Some(until) = &claim.stale_after {
            line.push_str(&format!(", stale after {until}"));
        }
    }
    if let Some(last) = item.answers.last().filter(|a| a.by_arbiter()) {
        line.push_str(&format!("\n  answered by arbiter: {}", last.answer));
        if item.status == jono::Status::Queued {
            line.push_str(&format!(
                "\n  override: paja work answer {} \"<your answer>\"",
                item.number
            ));
        }
    }
    if let (Some(brief), jono::Status::Escalated) = (&item.brief, item.status) {
        line.push('\n');
        line.push_str(&brief.describe());
    }
    if item.status == jono::Status::Escalated {
        for talk in &item.talk {
            line.push_str(&format!(
                "\n  you: {}\n  Mestari: {}",
                talk.said.trim().replace('\n', "\n    "),
                talk.reply.trim().replace('\n', "\n    ")
            ));
            if let Some(answer) = &talk.answer {
                line.push_str(&format!("\n    (answer offered: {answer})"));
            }
        }
        line.push_str(&format!(
            "\n  talk it through: paja work discuss {} \"<question or direction>\"",
            item.number
        ));
        line.push_str(&format!(
            "\n  answer: paja work answer {} \"<your answer>\"",
            item.number
        ));
    }
    line
}

/// `paja settings`: one line per setting.
pub fn settings(report: &Report) -> String {
    let width = report
        .settings
        .iter()
        .map(|s| s.key.len())
        .max()
        .unwrap_or(0);
    let shown = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".to_string(),
        other => other.to_string(),
    };
    report
        .settings
        .iter()
        .map(|s| {
            let value = if s.value.is_null() {
                format!("{} (default)", shown(&s.default))
            } else {
                shown(&s.value)
            };
            format!("{:width$}  {value}", s.key)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `paja triage`: each follow-up's verdict and reason, then what is left for the person.
pub fn triage(report: &TriageReport) -> String {
    let notes = report.retried_notes.iter().map(|note| match &note.error {
        None => format!(
            "noted on #{} that #{} was closed as its duplicate",
            note.on, note.number
        ),
        Some(error) => format!(
            "noting on #{} that #{} was closed as its duplicate failed again: {error}",
            note.on, note.number
        ),
    });
    if report.items.is_empty() {
        let mut lines = vec!["no open follow-up issues to triage".to_string()];
        lines.extend(notes);
        return lines.join("\n");
    }
    let mut lines: Vec<String> = report
        .items
        .iter()
        .map(|item| {
            let what = match (item.verdict, item.duplicate_of) {
                (Verdict::Keep, _) => "keep".to_string(),
                (Verdict::Duplicate, Some(of)) => format!("duplicate of #{of}"),
                (Verdict::Duplicate, None) => "duplicate".to_string(),
                (Verdict::AlreadyFixed, _) => "already fixed".to_string(),
                (Verdict::NotWorthDoing, _) => "not worth doing".to_string(),
            };
            let state = match (&item.error, item.closed) {
                // A closed item's error is its note's, which says it was closed.
                (Some(error), true) => format!(" ({error})"),
                (Some(error), false) => format!(" (not closed: {error})"),
                (None, true) => " (closed)".to_string(),
                (None, false) => String::new(),
            };
            format!(
                "#{} {}: {what}{state}\n    {}",
                item.number, item.title, item.reason
            )
        })
        .collect();
    if !report.not_worth_doing.is_empty() {
        lines.push(format!(
            "left open for you to decide (not worth doing): {}",
            report
                .not_worth_doing
                .iter()
                .map(|n| format!("#{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    lines.extend(notes);
    lines.join("\n")
}

/// The first seven characters of a commit.
fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}

/// `paja survey` and `paja huolto --axis`: what the run recorded, then each proposal with its
/// issue, the problems it cites and its spec, then those Paja refused.
pub fn survey(survey: &Survey) -> String {
    let base = short(&survey.base);
    let measured = survey
        .measured
        .map_or(String::new(), |n| format!(" (measured {n})"));
    let t = &survey.tally;
    let recorded = match &survey.too_big {
        Some(why) => format!("too big to look at, so nothing was recorded: {why}"),
        None => format!(
            "problems: {} new, {} seen again, {} gone; `paja huolto status` lists the open ones",
            t.new, t.seen, t.gone
        ),
    };
    let mut text = if survey.proposals.is_empty() {
        format!(
            "survey of {} at {base}{measured}: nothing proposed\n{recorded}",
            survey.repo
        )
    } else {
        format!(
            "survey of {} at {base}{measured}: {} proposal(s), each filed as a `Huolto:` issue \
             with no label\n{recorded}\n",
            survey.repo,
            survey.proposals.len()
        )
    };
    for (i, FiledProposal { proposal: p, issue }) in survey.proposals.iter().enumerate() {
        let issue = match issue {
            Filing::Filed { url } => format!("filed as {url}"),
            Filing::AlreadyOpen { url } => format!("already open as {url}"),
            Filing::Failed { error } => format!("not filed: {error}"),
        };
        text.push_str(&format!(
            "\n{}. {} ({})\n\n{}\n\n   issue: {issue}\n   problems: {}\n\n{}\n",
            i + 1,
            p.title,
            p.kind.name(),
            p.why,
            p.problems.join(", "),
            p.spec
        ));
    }
    for refused in &survey.refused {
        text.push_str(&format!("\nrefused: {}: {}", refused.title, refused.why));
    }
    if !survey.proposals.is_empty() {
        text.push_str("\nAdd the work label to the issues you want built, and close the rest.");
    }
    text
}

/// `paja huolto` without an axis: each due axis's run, or that none was due.
pub fn huolto(due: &Huolto) -> String {
    if due.runs.is_empty() {
        return format!("Huolto of {}: no axis is due", due.repo);
    }
    due.runs
        .iter()
        .map(|AxisRun { axis, ran }| match ran {
            Ran::Surveyed { survey: found } => format!("axis {axis}: {}", survey(found)),
            Ran::Failed { error } => format!("axis {axis}: failed: {error}"),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `paja huolto status`: each axis's open problems, then its measures, newest last.
pub fn huolto_status(status: &HuoltoStatus) -> String {
    let recorded = |a: &AxisRecord| !a.open.is_empty() || !a.measures.is_empty();
    if !status.axes.iter().any(recorded) {
        return format!(
            "Huolto has recorded no problem of {} yet; `paja huolto --axis <slug>` runs an axis",
            status.repo
        );
    }
    let mut lines = vec![format!("Huolto's record of {}", status.repo)];
    for axis in &status.axes {
        lines.push(format!("\naxis {}: {} open", axis.axis, axis.open.len()));
        for open in &axis.open {
            let (p, l) = (&open.problem, &open.problem.listed);
            let regressed = if p.regressed { " regressed" } else { "" };
            let issue = open
                .issue
                .map_or(String::new(), |n| format!(", proposed in #{n}"));
            lines.push(format!(
                "  {}{regressed} [{}] {}: {} (rule: {}{issue})",
                p.id, l.class, l.locus, l.summary, l.rule
            ));
            if let Some(introduced) = &p.introduced {
                let commit = short(&introduced.commit);
                lines.push(match &introduced.run {
                    Some(run) => format!(
                        "    came in with {commit}, landed by #{} in {} round(s)",
                        run.number, run.rounds
                    ),
                    None => format!("    came in with {commit}, not landed by Paja"),
                });
            }
        }
        let measures: Vec<String> = axis
            .measures
            .iter()
            .map(|m| match m.tally.measure {
                Some(n) => format!("{n} at {}", short(&m.base)),
                None => format!("none at {}", short(&m.base)),
            })
            .collect();
        if !measures.is_empty() {
            lines.push(format!("  measures, newest last: {}", measures.join(", ")));
        }
    }
    lines.push("\nclose one by hand: paja huolto close <id> --note \"<why>\"".to_string());
    lines.join("\n")
}

/// `paja run --check`: each check with its fix, then whether a run can start.
pub fn check(report: &ready::Report) -> String {
    let mut out = Vec::new();
    for check in &report.checks {
        out.push(format!(
            "{:<8}{:<8}{}: {}",
            check.status.as_str(),
            check.part.as_str(),
            check.name,
            check.detail
        ));
        if let Some(fix) = &check.fix {
            out.push(format!("                fix: {fix}"));
        }
    }
    out.push(if report.ok {
        "ready: no check failed".to_string()
    } else {
        "not ready: fix the failed checks above, then run `paja run --check` again".to_string()
    });
    out.push(format!("more on errors and fixes: {}", report.help));
    out.join("\n")
}

/// `paja run`: how the pass ended.
pub fn run(report: &RunReport) -> String {
    match report {
        RunReport::Idle => "nothing queued".to_string(),
        RunReport::Landed { number, pr, rounds } => {
            format!("#{number} landed in {rounds} round(s): {pr}")
        }
        RunReport::Escalated {
            number, question, ..
        } => format!(
            "#{number} escalated:\n{question}\n  answer: paja work answer {number} \"<your answer>\""
        ),
        RunReport::Arbitrated { number, answer, .. } => format!(
            "#{number} answered by the arbiter and queued again: {answer}\n  override: paja work \
             answer {number} \"<your answer>\""
        ),
        RunReport::Environment { number, pr, .. } => format!(
            "#{number}'s environment change {pr} landed; #{number} is queued again and goes on with it"
        ),
        RunReport::Waiting { number, why, .. } => {
            format!("#{number} waits, and nobody was asked:\n{why}")
        }
        RunReport::Stopped { number, .. } => {
            format!("stopped by Ctrl-C; #{number} resumes on the next `paja run`")
        }
        RunReport::UsageLimit {
            number, resets_at, ..
        } => match resets_at {
            Some(ms) => format!(
                "usage limit; #{number} resumes on the next `paja run` after {}",
                format_utc(*ms)
            ),
            None => format!("usage limit; #{number} resumes on the next `paja run`"),
        },
        RunReport::Paused { resets_at, .. } => format!(
            "a usage window hasn't reset; `paja run` can run again at {}",
            format_utc(*resets_at)
        ),
    }
}

/// What an idle `paja run --every` pass did: its triage or its survey, as those commands say it.
pub fn idle(work: &IdleWork) -> String {
    match work {
        IdleWork::Triage(report) => triage(report),
        IdleWork::Survey(found) => survey(found),
    }
}

/// An active item's run in one line: `running: round 2 of 3, fix (opus) since 14:02:11 UTC`.
pub fn live(run: &Value) -> Option<String> {
    let state = run["state"].as_str()?;
    let mut line = format!(
        "{state}: round {} of {}",
        run["round"].as_u64().unwrap_or(0),
        run["max_rounds"].as_u64().unwrap_or(0)
    );
    if let Some(step) = run["step"].as_object() {
        line.push_str(&format!(", {}", step["role"].as_str().unwrap_or("a step")));
        if let Some(model) = step.get("model").and_then(|m| m.as_str()) {
            line.push_str(&format!(" ({model})"));
        }
        if let Some(ms) = step.get("started_ms").and_then(|m| m.as_u64()) {
            let secs = ms / 1000 % 86_400;
            line.push_str(&format!(
                " since {:02}:{:02}:{:02} UTC",
                secs / 3600,
                secs / 60 % 60,
                secs % 60
            ));
        }
    }
    if let Some(pr) = run["pr"].as_str() {
        line.push_str(&format!(", {pr}"));
    }
    Some(line)
}

/// `answer` as an argument to type after `paja work answer N`: in single quotes, which keep the
/// text as it is in sh and in PowerShell alike, unless it holds one (PowerShell takes curly ones
/// for it too), a line break, or starts like a flag; then a placeholder.
fn confirm_arg(answer: &str) -> String {
    let quoting = [
        '\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}', '\n', '\r',
    ];
    if answer.contains(quoting) || answer.starts_with('-') {
        "\"<the answer>\"".to_string()
    } else {
        format!("'{answer}'")
    }
}

/// `paja work discuss`: Mestari's reply, and the answer it drew with the command that sends it.
pub fn talk(talk: &Discussion) -> String {
    let mut text = format!("Mestari: {}", talk.reply);
    if let Some(answer) = &talk.answer {
        text.push_str(&format!("\n\nThe answer, to send: {answer}"));
        text.push_str(&format!(
            "\n  confirm: paja work answer {} {}",
            talk.number,
            confirm_arg(answer)
        ));
    }
    if let Some(cost) = talk.cost_usd {
        text.push_str(&format!("\n  (cost ${cost:.2})"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mestari::{Kind, Listed, Measured, OpenProblem, Problem, Proposal, Refused, Tally};
    use serde_json::json;

    #[test]
    fn a_confirm_argument_is_quoted_only_where_quotes_hold() {
        assert_eq!(confirm_arg("Use v2"), "'Use v2'");
        for odd in ["don't", "don\u{2019}t", "a\rb", "a\nb", "-x"] {
            assert_eq!(confirm_arg(odd), "\"<the answer>\"", "{odd:?}");
        }
    }

    #[test]
    fn a_status_lists_each_axiss_open_problems_and_its_measures() {
        let empty = HuoltoStatus {
            repo: "acme/app".into(),
            axes: Vec::new(),
        };
        assert!(huolto_status(&empty).contains("no problem of acme/app yet"));
        let unrun = HuoltoStatus {
            repo: "acme/app".into(),
            axes: vec![AxisRecord {
                axis: "design".into(),
                open: Vec::new(),
                measures: Vec::new(),
            }],
        };
        assert!(huolto_status(&unrun).contains("no problem of acme/app yet"));
        let measured = |base: &str, measure| Measured {
            base: base.into(),
            ts_ms: 1,
            tally: Tally {
                measure,
                new: 0,
                seen: 0,
                gone: 0,
            },
        };
        let problem = Problem {
            id: "design-1".into(),
            listed: Listed {
                class: "long-function".into(),
                locus: "src/run.rs:12".into(),
                summary: "too long".into(),
                rule: "6".into(),
            },
            found: "0123456789".into(),
            seen: "0123456789".into(),
            regressed: false,
            introduced: None,
        };
        let mut came_in = serde_json::to_value(&problem).unwrap();
        came_in["id"] = json!("design-2");
        came_in["introduced"] = json!({"commit": "fedcba9876", "run": null});
        let mut landed = came_in.clone();
        landed["id"] = json!("design-3");
        landed["regressed"] = json!(true);
        landed["introduced"]["run"] = json!({"number": 12, "pr": "u", "rounds": 2});
        let [came_in, landed]: [Problem; 2] =
            [came_in, landed].map(|p| serde_json::from_value(p).unwrap());
        let open = |problem, issue| OpenProblem {
            problem,
            found_ms: 1,
            issue,
        };
        let status = HuoltoStatus {
            repo: "acme/app".into(),
            axes: vec![AxisRecord {
                axis: "design".into(),
                open: vec![
                    open(problem, None),
                    open(came_in, None),
                    open(landed, Some(40)),
                ],
                measures: vec![measured("0123456789", Some(3.0)), measured("abcdef0", None)],
            }],
        };
        let text = huolto_status(&status);
        for part in [
            "axis design: 3 open\n  design-1 [long-function] src/run.rs:12: too long (rule: 6)\n  \
             design-2",
            "design-2 [long-function] src/run.rs:12: too long (rule: 6)\n    came in with \
             fedcba9, not landed by Paja\n",
            "  design-3 regressed [long-function] src/run.rs:12: too long (rule: 6, proposed in \
             #40)\n    came in with fedcba9, landed by #12 in 2 round(s)\n",
            "measures, newest last: 3 at 0123456, none at abcdef0",
            "paja huolto close <id> --note",
        ] {
            assert!(text.contains(part), "{part:?} not in {text}");
        }
    }

    #[test]
    fn a_survey_says_why_under_each_title_before_its_issue() {
        let found = Survey {
            repo: "acme/app".into(),
            base: "0123456789".into(),
            proposals: vec![FiledProposal {
                proposal: Proposal {
                    kind: Kind::Fix,
                    title: "Split the round loop".into(),
                    why: "A change to one stage breaks another.".into(),
                    spec: "## Goal\n\nSplit it.".into(),
                    problems: vec!["design-1".into(), "design-2".into()],
                },
                issue: Filing::Filed { url: "u".into() },
            }],
            refused: vec![Refused {
                title: "Guess".into(),
                why: "it cites no problem".into(),
            }],
            measured: None,
            tally: Tally {
                measure: Some(4.0),
                new: 1,
                seen: 3,
                gone: 2,
            },
            too_big: None,
        };
        let text = survey(&found);
        assert!(
            text.contains("\nproblems: 1 new, 3 seen again, 2 gone; `paja huolto status`"),
            "{text}"
        );
        assert!(
            text.contains(
                "\n1. Split the round loop (fix)\n\nA change to one stage breaks another.\n\n   \
                 issue: filed as u\n   problems: design-1, design-2\n\n## Goal"
            ),
            "{text}"
        );
        assert!(
            text.contains("\nrefused: Guess: it cites no problem"),
            "{text}"
        );
    }
}
