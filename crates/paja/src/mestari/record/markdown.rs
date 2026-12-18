//! The run record as Markdown, rendered from a [`Record`] alone.

use super::{blocker_parts, Account, Finding, Record, Round, Spend, StepUsage};

/// Text on one line, for a list item.
pub(super) fn inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text as a Markdown quote, so headings or lists in it stay inside it.
fn quote(text: &str) -> String {
    text.trim()
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn code_list(paths: &[String]) -> String {
    if paths.is_empty() {
        return "none".to_string();
    }
    paths
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The first 12 characters of a commit; cut by chars so a malformed value can't split one.
pub(super) fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

fn model_of(model: &Option<String>) -> &str {
    model.as_deref().unwrap_or("the default model")
}

fn duration(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}m{:02}s", s / 60, s % 60)
}

fn step_spent(step: &StepUsage) -> String {
    let role = step.role.as_deref().unwrap_or(&step.step);
    let reviewer = step.reviewer.map(|n| format!(" {n}")).unwrap_or_default();
    let mut one = Spend::default();
    one.add(step);
    let figure = if one.unknown_steps > 0 {
        "spend not recorded".to_string()
    } else {
        let cost = step
            .cost_usd
            .map_or(String::new(), |c| format!("${c:.2}, "));
        format!("{cost}{} tokens, {}", one.tokens, duration(one.duration_ms))
    };
    format!("{role}{reviewer} on {}: {figure}", model_of(&step.model))
}

fn spend_line(spend: &Spend) -> String {
    let unknown = if spend.unknown_steps > 0 {
        format!(" ({} not recorded)", spend.unknown_steps)
    } else {
        String::new()
    };
    format!(
        "{} steps{unknown}: ${:.2}, {} tokens, {}",
        spend.steps,
        spend.cost_usd,
        spend.tokens,
        duration(spend.duration_ms)
    )
}

fn finding_lines(out: &mut Vec<String>, label: &str, findings: &[Finding]) {
    if findings.is_empty() {
        return;
    }
    out.push(format!("  - {label}:"));
    for finding in findings {
        out.push(format!("    - {}", inline(&finding.shown())));
    }
}

/// Who a step's account is of, as its heading names it.
fn account_title(account: &Account) -> String {
    match (account.role.as_str(), account.reviewer) {
        ("plan", _) => "the planner".to_string(),
        ("arbiter", n) => n.map_or("the arbiter".into(), |n| format!("arbiter {n}")),
        ("build" | "fix", _) => format!("the builder ({})", account.role),
        (role, Some(n)) => format!("reviewer {n} ({role})"),
        (role, None) => role.to_string(),
    }
}

/// A step's account under the step: a heading, the text quoted, and whether a transcript is
/// published.
fn account_lines(out: &mut Vec<String>, heading: &str, account: &Account) {
    out.push(String::new());
    out.push(format!("{heading} Account of {}", account_title(account)));
    out.push(String::new());
    out.push(quote(&account.text));
    if account.cut {
        out.push(String::new());
        out.push("(The account was cut to fit.)".to_string());
    }
    if let Some(transcript) = &account.transcript {
        out.push(String::new());
        out.push(format!("Transcript: {transcript}"));
    }
}

/// One round of a run: how it ended, its steps, checks, reviews, findings, spend and accounts.
fn round_lines(out: &mut Vec<String>, round: &Round) {
    out.push(String::new());
    out.push(format!(
        "#### Round {}: {}",
        round.round,
        round.verdict.as_deref().unwrap_or("not finished")
    ));
    out.push(String::new());
    if let Some(detail) = round.detail.as_deref().filter(|d| !d.trim().is_empty()) {
        out.push(quote(detail));
        out.push(String::new());
    }
    if !round.steps.is_empty() {
        let steps: Vec<String> = round
            .steps
            .iter()
            .map(|s| {
                let reviewer = s.reviewer.map(|n| format!(" {n}")).unwrap_or_default();
                match &s.model {
                    Some(model) => format!("{}{reviewer} on {model}", s.role),
                    None => format!("{}{reviewer}", s.role),
                }
            })
            .collect();
        out.push(format!("- Steps: {}", steps.join("; ")));
    }
    for step in &round.steps {
        let reviewer = step.reviewer.map(|n| format!(" {n}")).unwrap_or_default();
        for problem in &step.problems {
            out.push(format!(
                "- Problem reported by {}{reviewer}: {}",
                step.role,
                inline(problem)
            ));
        }
    }
    for check in &round.checks {
        let passed = check
            .checks_passed
            .map_or("passed".to_string(), |n| format!("{n} passed"));
        let commit = check
            .commit
            .as_deref()
            .map(|c| format!(" on `{}`", short(c)))
            .unwrap_or_default();
        let landing = if check.landing {
            " (the merge to land)"
        } else {
            ""
        };
        out.push(format!("- Vasara's checks: {passed}{commit}{landing}"));
    }
    if !round.changed.is_empty() {
        out.push(format!("- Changed: {}", code_list(&round.changed)));
    }
    for review in &round.reviews {
        let who = review
            .reviewer
            .map_or("Reviewer".to_string(), |n| format!("Reviewer {n}"));
        out.push(format!("- {who}: {}", review.verdict));
    }
    findings_part(out, round);
    if !round.spent.is_empty() {
        out.push("- Spent:".to_string());
        for step in &round.spent {
            out.push(format!("  - {}", step_spent(step)));
        }
    }
    accounts_part(out, round);
}

/// A round's findings, its approval, and whether the next round settled them.
fn findings_part(out: &mut Vec<String>, round: &Round) {
    let f = &round.findings;
    let any = f.feedback.is_some()
        || f.blockers.is_some()
        || !f.follow_ups.is_empty()
        || !f.noted.is_empty()
        || f.approved.as_ref().is_some_and(|a| !a.findings.is_empty());
    if any {
        out.push("- Findings:".to_string());
        if let Some(blockers) = &f.blockers {
            out.push("  - Blockers:".to_string());
            for part in blocker_parts(blockers) {
                out.push(format!("    - {}", inline(part)));
            }
        } else if let Some(feedback) = &f.feedback {
            out.push(format!("  - Sent back: {}", inline(feedback)));
        }
        finding_lines(out, "Handed on, outside the change", &f.follow_ups);
        finding_lines(out, "Noted, outside the change", &f.noted);
        if let Some(approved) = &f.approved {
            finding_lines(out, "Approved with", &approved.findings);
        }
    }
    if let Some(approved) = &f.approved {
        let commit = approved
            .commit
            .as_deref()
            .map(|c| format!(" `{}`", short(c)))
            .unwrap_or_default();
        let by = approved
            .reviewers
            .map(|n| format!(" by {n} reviewer{}", if n == 1 { "" } else { "s" }))
            .unwrap_or_default();
        out.push(format!("- Approved{commit}{by}"));
    }
    if let Some(settled) = &round.settled {
        out.push(format!("- Settled by the next round: {settled}"));
    }
}

/// Each agent step's account in a round, and the transcripts of steps that gave none.
fn accounts_part(out: &mut Vec<String>, round: &Round) {
    for account in &round.accounts {
        account_lines(out, "#####", account);
    }
    // A step with a transcript and no account (it gave no text) still shows it.
    for transcript in &round.transcripts {
        if round.accounts.iter().any(|a| transcript.is_of(a)) {
            continue;
        }
        out.push(String::new());
        out.push(format!(
            "##### Transcript of {}",
            account_title(&Account {
                round: transcript.round,
                role: transcript.role.clone(),
                reviewer: transcript.reviewer,
                text: String::new(),
                cut: false,
                transcript: None,
            })
        ));
        out.push(String::new());
        out.push(format!("Transcript: {}", transcript.shown()));
    }
}

/// The record as Markdown.
#[expect(clippy::too_many_lines, reason = "one fn per section")]
#[expect(clippy::cognitive_complexity, reason = "one fn per section")]
pub(super) fn markdown(record: &Record) -> String {
    let mut out: Vec<String> = Vec::new();
    out.push(format!(
        "# Run record: #{} {}",
        record.number,
        inline(&record.title)
    ));
    out.push(String::new());
    out.push(format!(
        "{} · status: {} · {}",
        record.repo, record.status, record.url
    ));

    out.push(String::new());
    out.push("## Spec".to_string());
    out.push(String::new());
    if record.spec.drafted {
        out.push("Drafted with `paja work draft`.".to_string());
        out.push(String::new());
    }
    if record.spec.body.trim().is_empty() {
        out.push("The issue has no text.".to_string());
    } else {
        out.push(quote(&record.spec.body));
    }

    out.push(String::new());
    out.push("## Plan".to_string());
    out.push(String::new());
    match &record.plan {
        None => out.push("No plan: the item ran without a factory.".to_string()),
        Some(plan) => {
            out.push(format!("- Files: {}", code_list(&plan.paths)));
            if let Some(source) = &plan.source {
                out.push(format!("- Source: {source}"));
            }
            if let Some(high) = plan.high_risk {
                out.push(format!("- Risk: {}", if high { "high" } else { "normal" }));
            }
            if let Some(error) = &plan.error {
                out.push(format!("- Planning failed: {}", inline(error)));
            }
            for problem in &plan.problems {
                out.push(format!("- Problem reported by plan: {}", inline(problem)));
            }
            if let Some(account) = &plan.account {
                account_lines(&mut out, "###", account);
                out.push(String::new());
            }
        }
    }
    for admission in &record.admitted {
        let worker = admission
            .worker
            .map_or("a worker".to_string(), |n| format!("worker {n}"));
        let risk = match admission.high_risk {
            Some(true) => ", high risk",
            Some(false) => ", normal risk",
            None => "",
        };
        let source = admission
            .source
            .as_deref()
            .map(|s| format!(" (from {s})"))
            .unwrap_or_default();
        out.push(format!(
            "- Admitted to {worker} for {}{source}{risk}",
            code_list(&admission.paths)
        ));
    }
    for drift in &record.drift {
        let worker = drift
            .worker
            .map_or("Its worker".to_string(), |n| format!("Worker {n}"));
        out.push(format!(
            "- {worker} touched files outside the admitted ones: {}",
            code_list(&drift.outside)
        ));
    }

    out.push(String::new());
    out.push("## Rounds".to_string());
    if record.runs.is_empty() {
        out.push(String::new());
        out.push("No run has started the item.".to_string());
    }
    for (n, run) in record.runs.iter().enumerate() {
        out.push(String::new());
        match &run.env {
            Some(env) => out.push(format!("### Run {} (environment `{env}`)", n + 1)),
            None => out.push(format!("### Run {}", n + 1)),
        }
        if run.rounds.is_empty() {
            out.push(String::new());
            out.push("No round recorded.".to_string());
        }
        for round in &run.rounds {
            round_lines(&mut out, round);
        }
    }

    if !record.arbiter.is_empty() {
        out.push(String::new());
        out.push("## Arbiter".to_string());
        out.push(String::new());
        for a in &record.arbiter {
            let round = a.round.map(|n| format!("round {n}, ")).unwrap_or_default();
            let mut line = format!("- {round}{} on {}", a.verdict, model_of(&a.model));
            if a.overruled {
                line.push_str(", overruled by Mestari");
            }
            if let Some(answer) = &a.answer {
                line.push_str(&format!(": answered {}", inline(answer)));
            }
            if let Some(question) = &a.question {
                line.push_str(&format!(": asked {}", inline(question)));
            }
            out.push(line);
            if let Some(account) = &a.account {
                account_lines(&mut out, "###", account);
                out.push(String::new());
            }
        }
    }

    if !record.escalations.is_empty() {
        out.push(String::new());
        out.push("## Escalations".to_string());
        for (n, e) in record.escalations.iter().enumerate() {
            out.push(String::new());
            let round = e.round.map(|r| format!(" (round {r})")).unwrap_or_default();
            out.push(format!("### Escalation {}{round}", n + 1));
            out.push(String::new());
            match &e.question {
                Some(question) => out.push(quote(question)),
                None => out.push("The question is not recorded.".to_string()),
            }
            if let Some(brief) = &e.brief {
                out.push(String::new());
                out.push(format!("- What it is: {}", inline(&brief.about)));
                out.push(format!("- What happened: {}", inline(&brief.happened)));
                out.push(format!("- The decision: {}", inline(&brief.decision)));
                for (i, option) in brief.options.iter().enumerate() {
                    let recommended = if brief.recommended == Some(i) {
                        if brief.why.trim().is_empty() {
                            " (recommended)".to_string()
                        } else {
                            format!(" (recommended: {})", inline(&brief.why))
                        }
                    } else {
                        String::new()
                    };
                    out.push(format!(
                        "- Option {}: {}{recommended}",
                        i + 1,
                        inline(option)
                    ));
                }
            }
            for talk in &e.talk {
                out.push(format!(
                    "- The person said: {}; Mestari replied: {}",
                    inline(&talk.said),
                    inline(&talk.reply)
                ));
            }
            out.push(String::new());
            match &e.answer {
                Some(answer) => out.push(format!("Answered: {}", inline(answer))),
                None => out.push("Not answered yet.".to_string()),
            }
        }
    }

    if !record.discarded.is_empty() {
        out.push(String::new());
        out.push("## Discarded steps".to_string());
        out.push(String::new());
        for d in &record.discarded {
            let session = d
                .session_id
                .as_deref()
                .map(|s| format!(" `{s}`"))
                .unwrap_or_default();
            out.push(format!(
                "- Run {}: a builder session{session} was thrown away",
                d.run
            ));
        }
    }

    if !record.failures.is_empty() {
        out.push(String::new());
        out.push("## Failures".to_string());
        out.push(String::new());
        for f in &record.failures {
            let what = match (f.round, f.worker) {
                (Some(r), _) => format!("Round {r}"),
                (None, Some(l)) => format!("Worker {l}"),
                (None, None) => "A worker".to_string(),
            };
            let detail = f
                .detail
                .as_deref()
                .map(|d| format!(": {}", inline(d)))
                .unwrap_or_default();
            out.push(format!(
                "- {what} {}{detail}",
                f.verdict.as_deref().unwrap_or("failed")
            ));
        }
    }

    if !record.reverts.is_empty() {
        out.push(String::new());
        out.push("## Reverts".to_string());
        out.push(String::new());
        for r in &record.reverts {
            match &r.pr {
                Some(pr) => out.push(format!("- Reopened after {pr} landed")),
                None => out.push("- Reopened after it landed".to_string()),
            }
        }
    }

    out.push(String::new());
    out.push("## Landing".to_string());
    out.push(String::new());
    if record.landing.pr.is_none()
        && record.landing.pushed.is_empty()
        && record.landing.landed.is_empty()
    {
        out.push("Not landed.".to_string());
    }
    if let Some(pr) = &record.landing.pr {
        out.push(format!("- Pull request: {pr}"));
    }
    for commit in &record.landing.pushed {
        out.push(format!("- Pushed `{}`", short(commit)));
    }
    for landed in &record.landing.landed {
        let rounds = landed
            .rounds
            .map(|n| format!(" after {n} round{}", if n == 1 { "" } else { "s" }))
            .unwrap_or_default();
        let merge = landed
            .merge_commit
            .as_deref()
            .map(|c| format!(" as `{}`", short(c)))
            .unwrap_or_default();
        out.push(format!(
            "- Landed {}{rounds}{merge}",
            landed.pr.as_deref().unwrap_or("")
        ));
    }

    out.push(String::new());
    out.push("## Spent".to_string());
    out.push(String::new());
    for role in &record.spent.by_role {
        out.push(format!(
            "- {} on {}: {}",
            role.role,
            model_of(&role.model),
            spend_line(&role.spend)
        ));
    }
    out.push(format!("- Total: {}", spend_line(&record.spent.total)));
    let mut text = out.join("\n");
    text.push('\n');
    text
}
