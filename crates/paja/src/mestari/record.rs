//! An item's run record: one account of how a work item was built, from the spec issue it came
//! from to its landing, rebuilt from the event log alone. It covers the plan and how the pool
//! admitted the item, every round (its steps, Vasara's checks, the files it touched, each
//! reviewer's verdict, the findings and whether the next round settled them, what each step
//! spent), the arbiter's decisions, escalations and the person's answers, discarded steps,
//! failures, reverts and the landing. `paja work record` and its MCP tool print it.
//!
//! It reads nothing but the log and starts no process. The same log always gives the same
//! record, Markdown included: nothing in it comes from the clock. A part an older log lacks, or
//! holds in a shape Paja can't read, is left out rather than failing the record.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use super::plan::EV_POOL_PLANNED;
use super::pool::{EV_POOL_ADMITTED, EV_POOL_DRIFT, EV_POOL_WORKER};
use super::{
    Finding, RoundVerdict, StepUsage, EV_ACCOUNT, EV_ARBITRATED, EV_CHANGED, EV_CHECKED,
    EV_DRAFTED, EV_ESCALATED, EV_LANDED, EV_PUSHED, EV_REVIEWED, EV_ROUND, EV_STARTED, EV_STEP,
    EV_STEP_DISCARDED, EV_TRANSCRIPT,
};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, Brief, Talk, WorkItem};

/// How a work item was built, as far as the log tells it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Record {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// The item's status now (`queued`, `active`, `landed`, `escalated`, `waiting`).
    pub status: String,
    pub spec: Spec,
    /// The latest plan of the item (`pool.planned`); None when it ran without a pool.
    pub plan: Option<PlanPart>,
    /// Each time a pool admitted it to a worker, oldest first.
    pub admitted: Vec<Admission>,
    /// Each time a worker's change touched files outside the ones it was admitted for.
    pub drift: Vec<Drift>,
    /// Every run of the item, oldest first, each with its rounds.
    pub runs: Vec<Run>,
    pub arbiter: Vec<Arbitration>,
    pub escalations: Vec<Escalation>,
    /// Builder sessions whose work was thrown away.
    pub discarded: Vec<Discarded>,
    pub failures: Vec<Failure>,
    /// The item reopened after it landed (say after a revert).
    pub reverts: Vec<Revert>,
    pub landing: Landing,
    pub spent: Spent,
    /// The record as Markdown, rendered from the fields above.
    pub markdown: String,
}

/// The spec issue the item came from.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Spec {
    /// The issue's text as Jono last imported or changed it.
    pub body: String,
    /// `paja work draft` drafted an issue of this title in this repository.
    pub drafted: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlanPart {
    pub paths: Vec<String>,
    pub source: Option<String>,
    pub high_risk: Option<bool>,
    pub error: Option<String>,
    /// The planning agent's own account (`run.account`, role `plan`); None when the plan came
    /// from a `Touches:` line, `.paja/open` said `off`, or the log is older.
    pub account: Option<Account>,
}

/// A step's own final account, as `.paja/open` published it (`run.account`), redacted.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Account {
    pub round: u32,
    pub role: String,
    pub reviewer: Option<u32>,
    pub text: String,
    /// The text was cut to fit.
    pub cut: bool,
    /// With `.paja/open`'s `full`, the step's transcript ([`Transcript::shown`]): a link to it
    /// on `paja-records`, or `not published (<reason>)`; older logs say `not published`. None
    /// otherwise.
    pub transcript: Option<String>,
}

/// Whether an agent step's transcript was published to `paja-records` (`run.transcript`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Transcript {
    pub round: u32,
    pub role: String,
    pub reviewer: Option<u32>,
    pub published: bool,
    /// The file on `paja-records`, at `commit`.
    pub path: Option<String>,
    pub commit: Option<String>,
    /// Why it was not published.
    pub reason: Option<String>,
    /// The file at its commit on the item's repository host, when the item's URL tells where
    /// that is.
    pub link: Option<String>,
}

impl Transcript {
    /// What the run record says of it: a link to the file, or why it is not published.
    fn shown(&self) -> String {
        match (&self.path, &self.commit, &self.link) {
            (Some(path), _, Some(link)) if self.published => format!("[{path}]({link})"),
            (Some(path), Some(commit), None) if self.published => format!(
                "`{path}` at `{}` on `{}`",
                short(commit),
                super::records::RECORDS_BRANCH
            ),
            _ => format!(
                "not published ({})",
                inline(self.reason.as_deref().unwrap_or("no reason recorded"))
            ),
        }
    }

    fn is_of(&self, account: &Account) -> bool {
        self.role == account.role && self.reviewer == account.reviewer
    }
}

/// The page of `path` at `commit` in the repository an issue at `url` is in: GitHub's
/// `<repository>/blob/<commit>/<path>`, from an issue URL `<repository>/issues/<n>`.
fn blob_link(url: &str, commit: &str, path: &str) -> Option<String> {
    let (repository, _) = url.split_once("/issues/")?;
    let safe = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
    };
    (repository.starts_with("https://") && safe(commit) && safe(path))
        .then(|| format!("{repository}/blob/{commit}/{path}"))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Admission {
    pub worker: Option<u64>,
    pub paths: Vec<String>,
    pub source: Option<String>,
    pub high_risk: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Drift {
    pub worker: Option<u64>,
    /// The files touched outside the admitted ones.
    pub outside: Vec<String>,
    pub admitted: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Run {
    /// The run's Ahjo environment, when the log names it.
    pub env: Option<String>,
    pub rounds: Vec<Round>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Round {
    pub round: u32,
    /// Each step as it started: build, fix and review roles, `checks`, `ci` and `land`.
    pub steps: Vec<Step>,
    /// Vasara's checks that passed in the round.
    pub checks: Vec<Checked>,
    /// The files the round's change touched against the default branch.
    pub changed: Vec<String>,
    pub reviews: Vec<Review>,
    /// How the round ended (`run.round`); None when the log has no end for it.
    pub verdict: Option<String>,
    pub detail: Option<String>,
    pub findings: Findings,
    /// Whether the next round settled the round's review findings: `settled`, `open`, or
    /// `not recorded` when the log can't tell. None when the round left no review findings.
    pub settled: Option<String>,
    /// What each agent step spent.
    pub spent: Vec<StepUsage>,
    /// Each agent step's own account, in the order the steps ended.
    pub accounts: Vec<Account>,
    /// Whether each agent step's transcript was published, with `.paja/open`'s `full`.
    pub transcripts: Vec<Transcript>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Step {
    pub role: String,
    pub model: Option<String>,
    pub reviewer: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Checked {
    pub commit: Option<String>,
    pub checks_passed: Option<u64>,
    /// The checks ran on Paja's own merge of the default branch at the turn to land.
    pub landing: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Review {
    pub reviewer: Option<u32>,
    pub verdict: String,
}

/// The findings a round recorded for the next one, or with its approval.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Findings {
    /// What the next round's builder was asked to address.
    pub feedback: Option<String>,
    /// What the reviewers asked for, which the next review narrows itself to.
    pub blockers: Option<String>,
    /// The findings outside the change handed on with the blockers.
    pub follow_ups: Vec<Finding>,
    /// The findings outside the change the review noted.
    pub noted: Vec<Finding>,
    /// Every reviewer approved: the commit and the findings it lands with.
    pub approved: Option<Approved>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Approved {
    pub commit: Option<String>,
    pub reviewers: Option<u64>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Arbitration {
    pub round: Option<u32>,
    /// `answer` (the item went on with it) or `escalate` (the person was asked).
    pub verdict: String,
    pub model: Option<String>,
    pub answer: Option<String>,
    pub question: Option<String>,
    /// Mestari turned the arbiter's answer into an escalation.
    pub overruled: bool,
    /// The arbiter's own account: its reasoning with its answer or question.
    pub account: Option<Account>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Escalation {
    /// The round the run escalated at, when the log says.
    pub round: Option<u32>,
    pub question: Option<String>,
    pub brief: Option<Brief>,
    /// The person's answer, once given.
    pub answer: Option<String>,
    /// The person's talk with Mestari about it.
    pub talk: Vec<Talk>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Discarded {
    /// Which run of the item, from 1.
    pub run: usize,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Failure {
    /// `round` for a round that ended in an error or a stop, `worker` for a pool worker that ended
    /// in an error.
    pub kind: String,
    pub round: Option<u32>,
    pub worker: Option<u64>,
    pub verdict: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Revert {
    /// The pull request that had landed before the item was reopened.
    pub pr: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Landing {
    /// The item's latest pull request.
    pub pr: Option<String>,
    /// The commits Mestari pushed to land it, oldest first.
    pub pushed: Vec<String>,
    pub landed: Vec<Landed>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Landed {
    pub pr: Option<String>,
    pub rounds: Option<u64>,
    pub merge_commit: Option<String>,
}

/// What a set of steps spent. A step missing a token figure is counted in
/// `unknown_steps` and adds nothing, as in `usage.rs`; a step with tokens but no cost adds
/// its tokens and time and no cost.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Spend {
    pub steps: u64,
    pub unknown_steps: u64,
    pub cost_usd: f64,
    /// Input, output, cache read and cache creation tokens added up.
    pub tokens: u64,
    pub duration_ms: u64,
}

impl Spend {
    fn add(&mut self, step: &StepUsage) {
        self.steps += 1;
        // Unknown is decided by the token figures alone, as `usage.rs` does; a missing cost
        // adds nothing.
        let (Some(i), Some(o), Some(r), Some(c)) = (
            step.input_tokens,
            step.output_tokens,
            step.cache_read_input_tokens,
            step.cache_creation_input_tokens,
        ) else {
            self.unknown_steps += 1;
            return;
        };
        self.tokens += i + o + r + c;
        self.cost_usd += step.cost_usd.unwrap_or(0.0);
        self.duration_ms += step.duration_ms.unwrap_or(0);
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RoleSpend {
    pub role: String,
    /// The model `.paja/models` asked for; None for the account's default.
    pub model: Option<String>,
    #[serde(flatten)]
    pub spend: Spend,
}

/// Every agent step of the item: its rounds, the arbiter and the person's talk with Mestari.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Spent {
    pub by_role: Vec<RoleSpend>,
    pub total: Spend,
}

/// The record of item `number` of `repo` (`owner/name`), from the home's event log.
pub fn record(home: &Home, repo: &str, number: u64) -> Result<Record> {
    let events = home.events().read_all()?;
    let item = jono::replay_repo(&events, repo)?
        .remove(&number)
        .with_context(|| {
            format!("no work item #{number} in {repo}; run `paja work sync` in its checkout")
        })?;
    Ok(from_events(&events, &item))
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn small(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok())
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A `run.account`'s data, or None when it has no text to show.
fn account_of(data: &Value) -> Option<Account> {
    Some(Account {
        round: small(&data["round"]).unwrap_or(0),
        role: text(&data["role"]).unwrap_or_else(|| "unknown".to_string()),
        reviewer: small(&data["reviewer"]),
        text: text(&data["text"]).filter(|t| !t.trim().is_empty())?,
        cut: data["cut"] == true,
        transcript: text(&data["transcript"]),
    })
}

fn findings(v: &Value) -> Vec<Finding> {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

fn usages(v: &Value) -> Vec<StepUsage> {
    v.as_array()
        .map(|steps| {
            steps
                .iter()
                .filter_map(|s| serde_json::from_value(s.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// [`record`] over events already read, for `item` as replayed from them.
#[expect(clippy::too_many_lines, reason = "one fn per section")]
#[expect(clippy::cognitive_complexity, reason = "one fn per section")]
pub fn from_events(events: &[Event], item: &WorkItem) -> Record {
    let mine: Vec<&Event> = jono::item_events(events, &item.repo, item.number).collect();
    let first_title = mine
        .iter()
        .find(|e| e.kind == jono::EV_IMPORTED)
        .and_then(|e| e.data["title"].as_str())
        .unwrap_or(&item.title);
    let drafted = events.iter().any(|e| {
        e.kind == EV_DRAFTED
            && e.data["repo"] == item.repo.as_str()
            && e.data["failed"] != true
            && e.data["title"]
                .as_str()
                .is_some_and(|t| t == first_title || t == item.title)
    });
    let mut record = Record {
        repo: item.repo.clone(),
        number: item.number,
        title: item.title.clone(),
        url: item.url.clone(),
        status: item.status.as_str().to_string(),
        spec: Spec {
            body: item.body.clone(),
            drafted,
        },
        plan: None,
        admitted: Vec::new(),
        drift: Vec::new(),
        runs: Vec::new(),
        arbiter: Vec::new(),
        escalations: Vec::new(),
        discarded: Vec::new(),
        failures: Vec::new(),
        reverts: Vec::new(),
        landing: Landing::default(),
        spent: Spent::default(),
        markdown: String::new(),
    };
    let mut spend: BTreeMap<(String, Option<String>), Spend> = BTreeMap::new();
    let mut count = |steps: &[StepUsage], total: &mut Spend| {
        for step in steps {
            let role = step.role.clone().unwrap_or_else(|| step.step.clone());
            spend
                .entry((role, step.model.clone()))
                .or_default()
                .add(step);
            total.add(step);
        }
    };
    let mut total = Spend::default();
    let mut landed_pr: Option<String> = None;
    // The arbiter's account is recorded just before its `run.arbitrated`.
    let mut arbiter_account: Option<Account> = None;
    for event in &mine {
        let data = &event.data;
        match event.kind.as_str() {
            EV_POOL_PLANNED => {
                record.plan = Some(PlanPart {
                    paths: strings(&data["paths"]),
                    source: text(&data["source"]),
                    high_risk: data["high_risk"].as_bool(),
                    error: text(&data["error"]),
                    account: None,
                })
            }
            EV_ACCOUNT => {
                let Some(account) = account_of(data) else {
                    continue;
                };
                match account.role.as_str() {
                    "plan" => {
                        if let Some(plan) = record.plan.as_mut() {
                            plan.account = Some(account);
                        }
                    }
                    "arbiter" => arbiter_account = Some(account),
                    _ => {
                        let round = round_of(&mut record.runs, account.round);
                        // A step's transcript is recorded just before its account.
                        let transcript = round.transcripts.iter().rev().find(|t| t.is_of(&account));
                        let account = Account {
                            transcript: transcript.map(Transcript::shown).or(account.transcript),
                            ..account
                        };
                        round.accounts.push(account);
                    }
                }
            }
            EV_TRANSCRIPT => {
                let round = small(&data["round"]).unwrap_or(0);
                let path = text(&data["path"]);
                let commit = text(&data["commit"]);
                let published = data["published"] == true;
                let link = match (&path, &commit) {
                    (Some(path), Some(commit)) if published => blob_link(&item.url, commit, path),
                    _ => None,
                };
                round_of(&mut record.runs, round)
                    .transcripts
                    .push(Transcript {
                        round,
                        role: text(&data["role"]).unwrap_or_else(|| "unknown".to_string()),
                        reviewer: small(&data["reviewer"]),
                        published,
                        path,
                        commit,
                        reason: text(&data["reason"]),
                        link,
                    });
            }
            EV_POOL_ADMITTED => record.admitted.push(Admission {
                worker: data["worker"].as_u64(),
                paths: strings(&data["paths"]),
                source: text(&data["source"]),
                high_risk: data["high_risk"].as_bool(),
            }),
            EV_POOL_DRIFT => record.drift.push(Drift {
                worker: data["worker"].as_u64(),
                outside: strings(&data["outside"]),
                admitted: strings(&data["admitted"]),
            }),
            EV_POOL_WORKER if data["stage"] == "done" && data["outcome"] == "error" => {
                record.failures.push(Failure {
                    kind: "worker".to_string(),
                    round: None,
                    worker: data["worker"].as_u64(),
                    verdict: Some(RoundVerdict::Error.to_string()),
                    detail: text(&data["error"]),
                })
            }
            EV_STARTED => record.runs.push(Run {
                env: text(&data["env"]),
                rounds: Vec::new(),
            }),
            EV_STEP | EV_CHECKED | EV_CHANGED | EV_REVIEWED | EV_ROUND => {
                let round = round_of(&mut record.runs, small(&data["round"]).unwrap_or(0));
                match event.kind.as_str() {
                    EV_STEP => {
                        round.steps.push(Step {
                            role: text(&data["role"]).unwrap_or_else(|| "unknown".to_string()),
                            model: text(&data["model"]),
                            reviewer: small(&data["reviewer"]),
                        });
                        if let Some(pr) = text(&data["pr"]) {
                            record.landing.pr = Some(pr);
                        }
                    }
                    EV_CHECKED => round.checks.push(Checked {
                        commit: text(&data["commit"]),
                        checks_passed: data["checks_passed"].as_u64(),
                        landing: data["landing"] == true,
                    }),
                    EV_CHANGED => {
                        for path in strings(&data["paths"]) {
                            if !round.changed.contains(&path) {
                                round.changed.push(path);
                            }
                        }
                    }
                    EV_REVIEWED => round.reviews.push(Review {
                        reviewer: small(&data["reviewer"]),
                        verdict: text(&data["verdict"]).unwrap_or_default(),
                    }),
                    _ => {
                        // A later `run.round` of the same round is how it ended (a failure at
                        // the turn to land, say): its verdict wins, and both rounds' steps count.
                        let steps = usages(&data["steps"]);
                        count(&steps, &mut total);
                        round.spent.extend(steps);
                        round.verdict = text(&data["verdict"]).or(round.verdict.take());
                        round.detail = text(&data["detail"]).or(round.detail.take());
                        let next = &data["next"];
                        if next.is_object() {
                            round.findings.feedback = text(&next["feedback"])
                                .filter(|f| !f.trim().is_empty())
                                .or(round.findings.feedback.take());
                            let prior = &next["prior"];
                            if let Some(blockers) =
                                text(&prior["blockers"]).filter(|b| !b.trim().is_empty())
                            {
                                round.findings.blockers = Some(blockers);
                            }
                            if prior.is_object() {
                                round.findings.follow_ups = findings(&prior["follow_ups"]);
                            }
                            if next["noted"].is_array() {
                                round.findings.noted = findings(&next["noted"]);
                            }
                        }
                        if data["noted"].is_array() {
                            round.findings.noted = findings(&data["noted"]);
                        }
                        let approved = &data["approved"];
                        if approved.is_object() {
                            round.findings.approved = Some(Approved {
                                commit: text(&approved["commit"]),
                                reviewers: approved["reviewers"].as_u64(),
                                findings: findings(&approved["findings"]),
                            });
                        }
                        let failed = round.verdict.as_deref().map(RoundVerdict::of);
                        if failed.is_some_and(|v| v.is_error_or_stopped()) {
                            record.failures.push(Failure {
                                kind: "round".to_string(),
                                round: Some(round.round),
                                worker: None,
                                verdict: round.verdict.clone(),
                                detail: round.detail.clone(),
                            });
                        }
                    }
                }
            }
            EV_STEP_DISCARDED => record.discarded.push(Discarded {
                run: record.runs.len().max(1),
                session_id: text(&data["session_id"]),
            }),
            EV_ARBITRATED => {
                count(&usages(&data["steps"]), &mut total);
                record.arbiter.push(Arbitration {
                    round: small(&data["round"]),
                    verdict: text(&data["verdict"]).unwrap_or_default(),
                    model: text(&data["model"]),
                    answer: text(&data["answer"]),
                    question: text(&data["question"]),
                    overruled: data["overruled"] == true,
                    account: arbiter_account.take(),
                });
            }
            jono::EV_STATUS if data["status"] == "escalated" => {
                record.escalations.push(Escalation {
                    round: None,
                    question: text(&data["note"]),
                    brief: serde_json::from_value(data["brief"].clone()).ok(),
                    answer: None,
                    talk: Vec::new(),
                })
            }
            EV_ESCALATED => {
                let round = small(&data["rounds"]);
                match record
                    .escalations
                    .last_mut()
                    .filter(|e| e.round.is_none() && e.answer.is_none())
                {
                    Some(escalation) => escalation.round = round,
                    None => record.escalations.push(Escalation {
                        round,
                        question: None,
                        brief: None,
                        answer: None,
                        talk: Vec::new(),
                    }),
                }
            }
            jono::EV_ANSWERED if data["by"] != jono::BY_ARBITER => {
                let answer = text(&data["answer"]);
                match record.escalations.last_mut().filter(|e| e.answer.is_none()) {
                    Some(escalation) => escalation.answer = answer,
                    None => record.escalations.push(Escalation {
                        round: None,
                        question: text(&data["question"]),
                        brief: None,
                        answer,
                        talk: Vec::new(),
                    }),
                }
            }
            jono::EV_DISCUSSED => {
                count(&usages(&data["steps"]), &mut total);
                let reply = text(&data["reply"]);
                if let (Some(reply), false, Some(escalation)) =
                    (reply, data["failed"] == true, record.escalations.last_mut())
                {
                    let cost_usd = usages(&data["steps"])
                        .iter()
                        .filter_map(|s| s.cost_usd)
                        .reduce(|a, b| a + b);
                    escalation.talk.push(Talk {
                        said: text(&data["said"]).unwrap_or_default(),
                        reply,
                        answer: text(&data["answer"]),
                        cost_usd,
                    });
                }
            }
            EV_PUSHED => {
                if let Some(commit) = text(&data["commit"]) {
                    record.landing.pushed.push(commit);
                }
            }
            EV_LANDED => {
                let pr = text(&data["pr"]);
                if pr.is_some() {
                    record.landing.pr = pr.clone();
                }
                landed_pr = Some(pr.clone().unwrap_or_default());
                record.landing.landed.push(Landed {
                    pr,
                    rounds: data["rounds"].as_u64(),
                    merge_commit: text(&data["merge_commit"]),
                });
            }
            jono::EV_REOPENED => {
                if let Some(pr) = landed_pr.take() {
                    record.reverts.push(Revert {
                        pr: Some(pr).filter(|p| !p.is_empty()),
                    });
                }
            }
            _ => {}
        }
    }
    settle(&mut record.runs);
    record.spent = Spent {
        by_role: spend
            .into_iter()
            .map(|((role, model), spend)| RoleSpend { role, model, spend })
            .collect(),
        total,
    };
    record.markdown = markdown(&record);
    record
}

/// The current run's round `number`, made when it is new. Rounds before any `run.started` (an
/// older log) go in a run of their own.
fn round_of(runs: &mut Vec<Run>, number: u32) -> &mut Round {
    if runs.is_empty() {
        runs.push(Run {
            env: None,
            rounds: Vec::new(),
        });
    }
    let run = runs.last_mut().expect("a run was just made");
    let at = match run.rounds.iter().rposition(|r| r.round == number) {
        Some(at) => at,
        None => {
            run.rounds.push(Round {
                round: number,
                steps: Vec::new(),
                checks: Vec::new(),
                changed: Vec::new(),
                reviews: Vec::new(),
                verdict: None,
                detail: None,
                findings: Findings::default(),
                settled: None,
                spent: Vec::new(),
                accounts: Vec::new(),
                transcripts: Vec::new(),
            });
            run.rounds.len() - 1
        }
    };
    &mut run.rounds[at]
}

/// The blockers of a round, one per paragraph.
fn blocker_parts(blockers: &str) -> Vec<&str> {
    blockers
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// Whether each round's review findings were settled by the round after it: its review
/// approved, or it no longer listed them as blockers. A round after it that ran no review (or
/// none at all) can't tell.
fn settle(runs: &mut [Run]) {
    let flat: Vec<(usize, usize)> = runs
        .iter()
        .enumerate()
        .flat_map(|(r, run)| (0..run.rounds.len()).map(move |i| (r, i)))
        .collect();
    for (at, &(r, i)) in flat.iter().enumerate() {
        let round = &runs[r].rounds[i];
        let Some(blockers) = round.findings.blockers.clone() else {
            continue;
        };
        let next = flat
            .get(at + 1)
            .map(|&(nr, ni)| &runs[nr].rounds[ni])
            .filter(|n| n.round == round.round + 1);
        let settled = match next {
            Some(next) if next.findings.approved.is_some() || all_land(next) => "settled",
            Some(next) => match &next.findings.blockers {
                Some(later) => {
                    let later = blocker_parts(later);
                    if blocker_parts(&blockers).iter().any(|b| later.contains(b)) {
                        "open"
                    } else {
                        "settled"
                    }
                }
                None => "not recorded",
            },
            None => "not recorded",
        };
        runs[r].rounds[i].settled = Some(settled.to_string());
    }
}

/// The round's review approved ([`RoundVerdict::approved`]), and it sent nothing back.
fn all_land(round: &Round) -> bool {
    round.findings.blockers.is_none()
        && round
            .verdict
            .as_deref()
            .is_some_and(|v| RoundVerdict::of(v).approved())
}

/// Text on one line, for a list item.
fn inline(text: &str) -> String {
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
fn short(commit: &str) -> String {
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

/// The record as Markdown.
#[expect(clippy::too_many_lines, reason = "one fn per section")]
#[expect(clippy::cognitive_complexity, reason = "one fn per section")]
fn markdown(record: &Record) -> String {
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
        None => out.push("No plan: the item ran without a pool.".to_string()),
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
                finding_lines(&mut out, "Handed on, outside the change", &f.follow_ups);
                finding_lines(&mut out, "Noted, outside the change", &f.noted);
                if let Some(approved) = &f.approved {
                    finding_lines(&mut out, "Approved with", &approved.findings);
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
            if !round.spent.is_empty() {
                out.push("- Spent:".to_string());
                for step in &round.spent {
                    out.push(format!("  - {}", step_spent(step)));
                }
            }
            for account in &round.accounts {
                account_lines(&mut out, "#####", account);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jono::Status;
    use serde_json::json;

    fn event(seq: u64, kind: &str, mut data: Value) -> Event {
        data["repo"] = json!("acme/app");
        data["number"] = json!(7);
        Event {
            v: 1,
            seq,
            ts_ms: seq * 1000,
            kind: kind.to_string(),
            data,
        }
    }

    fn item(status: Status) -> WorkItem {
        serde_json::from_value(json!({
            "repo": "acme/app", "number": 7, "title": "Add a parser", "body": "Parse it.",
            "url": "https://github.com/acme/app/issues/7", "open": true, "status": status,
        }))
        .unwrap()
    }

    fn step(role: &str, cost: f64) -> Value {
        json!({"step": role, "role": role, "model": "opus", "input_tokens": 10,
            "output_tokens": 2, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0,
            "cost_usd": cost, "num_turns": 3, "duration_ms": 60000, "session_id": "s"})
    }

    fn log() -> Vec<Event> {
        let pr = "https://github.com/acme/app/pull/9";
        vec![
            event(
                1,
                jono::EV_IMPORTED,
                json!({"title": "Add a parser", "body": "Parse it.",
                "url": "https://github.com/acme/app/issues/7"}),
            ),
            event(
                2,
                EV_POOL_PLANNED,
                json!({"paths": ["src/parse.rs"], "source": "touches",
                "high_risk": false}),
            ),
            event(
                3,
                EV_POOL_ADMITTED,
                json!({"worker": 1, "paths": ["src/parse.rs"],
                "source": "touches", "high_risk": false}),
            ),
            event(4, EV_STARTED, json!({"env": "app-1"})),
            event(
                5,
                EV_STEP,
                json!({"round": 1, "role": "build", "model": "opus"}),
            ),
            event(6, EV_STEP_DISCARDED, json!({"session_id": "lost"})),
            event(7, EV_STEP, json!({"round": 1, "role": "checks"})),
            event(
                8,
                EV_CHECKED,
                json!({"round": 1, "commit": "abc123", "checks_passed": 3}),
            ),
            event(
                9,
                EV_CHANGED,
                json!({"round": 1, "paths": ["src/parse.rs"]}),
            ),
            event(
                10,
                EV_STEP,
                json!({"round": 1, "role": "review", "model": "opus",
                "reviewer": 1}),
            ),
            event(
                11,
                EV_REVIEWED,
                json!({"round": 1, "reviewer": 1, "verdict": "changes"}),
            ),
            event(
                12,
                EV_ROUND,
                json!({"round": 1, "verdict": "changes",
                "detail": "the parser drops a line", "steps": [step("build", 0.5),
                    step("review", 0.25)],
                "next": {"feedback": "A reviewer asked for changes", "prior": {
                    "reviewed": "abc123", "blockers": "[bug] The parser drops a line",
                    "follow_ups": [{"kind": "outside", "finding": "The lexer is slow"}]}}}),
            ),
            event(
                13,
                EV_STEP,
                json!({"round": 2, "role": "fix", "model": "sonnet"}),
            ),
            event(
                14,
                EV_REVIEWED,
                json!({"round": 2, "reviewer": 1, "verdict": "land"}),
            ),
            event(
                15,
                EV_ROUND,
                json!({"round": 2, "verdict": "land", "detail": "fine",
                "steps": [step("fix", 0.125)], "noted": [],
                "approved": {"reviewed": "def456", "commit": "def456", "reviewers": 1,
                    "findings": [{"kind": "nit", "finding": "Rename x"}]}}),
            ),
            event(
                16,
                EV_ARBITRATED,
                json!({"round": 2, "verdict": "answer", "model": "opus",
                "answer": "Keep the old name", "steps": [step("arbiter", 0.0625)]}),
            ),
            event(
                17,
                jono::EV_STATUS,
                json!({"status": "escalated",
                "note": "Which branch should it target?", "brief": {"about": "a parser",
                    "happened": "two rounds", "decision": "the branch",
                    "options": ["main", "next"], "recommended": 0, "why": "simpler"}}),
            ),
            event(18, EV_ESCALATED, json!({"rounds": 2})),
            event(
                19,
                jono::EV_ANSWERED,
                json!({"question": "Which branch should it target?",
                "answer": "main"}),
            ),
            event(
                20,
                jono::EV_STATUS,
                json!({"status": "queued", "note": null}),
            ),
            event(21, EV_STARTED, json!({"env": "app-1"})),
            event(
                22,
                EV_ROUND,
                json!({"round": 1, "verdict": "error",
                "detail": "gh failed", "steps": "not a list"}),
            ),
            event(23, EV_STARTED, json!({"env": "app-1"})),
            event(24, EV_STEP, json!({"round": 1, "role": "ci", "pr": pr})),
            event(25, EV_PUSHED, json!({"commit": "def456"})),
            event(
                26,
                EV_LANDED,
                json!({"pr": pr, "rounds": 2, "merge_commit": "fff000"}),
            ),
            event(27, jono::EV_REOPENED, json!({})),
        ]
    }

    #[test]
    fn a_record_tells_how_the_item_was_built() {
        let record = from_events(&log(), &item(Status::Queued));
        assert_eq!((record.number, record.status.as_str()), (7, "queued"));
        assert_eq!(record.spec.body, "Parse it.");
        assert!(!record.spec.drafted);
        let plan = record.plan.clone().unwrap();
        assert_eq!(plan.paths, ["src/parse.rs"]);
        assert_eq!(plan.high_risk, Some(false));
        assert_eq!(record.admitted[0].worker, Some(1));
        assert_eq!(record.runs.len(), 3);
        let rounds = &record.runs[0].rounds;
        assert_eq!(rounds.len(), 2);
        let first = &rounds[0];
        assert_eq!(first.verdict.as_deref(), Some("changes"));
        assert_eq!(first.checks[0].checks_passed, Some(3));
        assert_eq!(first.changed, ["src/parse.rs"]);
        assert_eq!(first.reviews[0].verdict, "changes");
        assert_eq!(first.steps[2].reviewer, Some(1));
        assert_eq!(
            first.findings.blockers.as_deref(),
            Some("[bug] The parser drops a line")
        );
        assert_eq!(first.findings.follow_ups[0].text, "The lexer is slow");
        assert_eq!(first.settled.as_deref(), Some("settled"));
        assert_eq!(first.spent.len(), 2);
        let second = &rounds[1];
        assert_eq!(second.findings.approved.as_ref().unwrap().findings.len(), 1);
        assert_eq!(second.settled, None);
        assert_eq!(
            record.arbiter[0].answer.as_deref(),
            Some("Keep the old name")
        );
        let escalation = &record.escalations[0];
        assert_eq!(escalation.round, Some(2));
        assert_eq!(escalation.answer.as_deref(), Some("main"));
        assert_eq!(escalation.brief.as_ref().unwrap().recommended, Some(0));
        assert_eq!(record.discarded[0].session_id.as_deref(), Some("lost"));
        assert_eq!(record.failures.len(), 1);
        assert_eq!(record.failures[0].verdict.as_deref(), Some("error"));
        let pr = "https://github.com/acme/app/pull/9";
        assert_eq!(record.landing.pr.as_deref(), Some(pr));
        assert_eq!(record.landing.pushed, ["def456"]);
        assert_eq!(record.reverts[0].pr.as_deref(), Some(pr));
        // The build, review and fix steps and the arbiter's; the errored round's can't be read.
        let total = &record.spent.total;
        assert_eq!((total.steps, total.unknown_steps), (4, 0));
        assert_eq!(total.cost_usd, 0.9375);
        assert_eq!(total.tokens, 48);
        let roles: Vec<&str> = record
            .spent
            .by_role
            .iter()
            .map(|r| r.role.as_str())
            .collect();
        assert_eq!(roles, ["arbiter", "build", "fix", "review"]);

        let md = &record.markdown;
        for part in [
            "# Run record: #7 Add a parser",
            "> Parse it.",
            "- Files: `src/parse.rs`",
            "- Admitted to worker 1",
            "#### Round 1: changes",
            "- Vasara's checks: 3 passed on `abc123`",
            "- Reviewer 1: changes",
            "    - [bug] The parser drops a line",
            "- Settled by the next round: settled",
            "#### Round 2: land",
            "    - [nit] Rename x",
            "build on opus: $0.50",
            "## Arbiter",
            "answered Keep the old name",
            "> Which branch should it target?",
            "- Option 1: main (recommended: simpler)",
            "Answered: main",
            "## Discarded steps",
            "`lost`",
            "- Round 1 error: gh failed",
            "- Reopened after https://github.com/acme/app/pull/9 landed",
            "- Pushed `def456`",
            "- Total: 4 steps: $0.94",
        ] {
            assert!(md.contains(part), "{part:?} missing from:\n{md}");
        }
    }

    #[test]
    fn findings_still_listed_by_the_next_review_are_open_and_a_missing_review_is_unknown() {
        let mut events = log();
        events.truncate(13);
        // Round 2 lists the same blocker again.
        events.push(event(
            14,
            EV_ROUND,
            json!({"round": 2, "verdict": "changes", "next": {"feedback": "again",
                "prior": {"reviewed": "x", "blockers": "[bug] The parser drops a line\n\nNew"}}}),
        ));
        let record = from_events(&events, &item(Status::Active));
        assert_eq!(record.runs[0].rounds[0].settled.as_deref(), Some("open"));
        // Round 2's own blockers: no round after it.
        assert_eq!(
            record.runs[0].rounds[1].settled.as_deref(),
            Some("not recorded")
        );
        events.truncate(13);
        let record = from_events(&events, &item(Status::Active));
        assert_eq!(
            record.runs[0].rounds[0].settled.as_deref(),
            Some("not recorded")
        );
        assert!(record.markdown.contains("#### Round 2: not finished"));
    }

    #[test]
    fn an_old_or_malformed_log_still_gives_a_record() {
        let events = vec![
            event(
                1,
                jono::EV_IMPORTED,
                json!({"title": "Add a parser", "body": "",
                "url": "u"}),
            ),
            // No `run.started`, no `pool.planned`, no model, steps that aren't a list or can't
            // be read, findings of the wrong shape.
            event(2, EV_STEP, json!({"round": 1, "role": "build"})),
            event(
                3,
                EV_ROUND,
                json!({"round": 1, "verdict": "changes", "steps": "no",
                "next": {"feedback": 5, "prior": "no"}, "noted": "no"}),
            ),
            event(
                4,
                EV_ROUND,
                json!({"round": "two", "steps": [{"cost_usd": "x"},
                {"step": "build"}]}),
            ),
            event(5, EV_POOL_ADMITTED, json!({"worker": "x", "paths": "no"})),
            event(6, EV_ESCALATED, json!({})),
            event(7, EV_LANDED, json!({})),
            event(8, jono::EV_REOPENED, json!({})),
        ];
        let mut bare = item(Status::Queued);
        bare.body = String::new();
        let record = from_events(&events, &bare);
        assert!(record.plan.is_none());
        assert!(record
            .markdown
            .contains("No plan: the item ran without a pool."));
        assert_eq!(record.runs.len(), 1);
        assert_eq!(record.runs[0].rounds[0].steps[0].model, None);
        assert!(record.runs[0].rounds[0].spent.is_empty());
        // The readable step counts, as unknown: its figures are missing.
        assert_eq!(record.spent.total.steps, 1);
        assert_eq!(record.spent.total.unknown_steps, 1);
        assert_eq!(record.escalations[0].question, None);
        assert_eq!(record.reverts, [Revert { pr: None }]);
        assert!(record.markdown.contains("The issue has no text."));
    }

    #[test]
    fn a_step_with_tokens_but_no_cost_still_adds_its_tokens() {
        let mut no_cost = step("build", 0.0);
        no_cost.as_object_mut().unwrap().remove("cost_usd");
        let events = vec![event(
            1,
            EV_ROUND,
            json!({"round": 1, "verdict": "approved", "steps": [no_cost, step("review", 1.5)]}),
        )];
        let record = from_events(&events, &item(Status::Queued));
        let total = &record.spent.total;
        assert_eq!(total.steps, 2);
        assert_eq!(total.unknown_steps, 0);
        assert_eq!(total.tokens, 24);
        assert_eq!(total.cost_usd, 1.5);
    }

    #[test]
    fn a_multibyte_commit_is_shortened_by_characters() {
        let odd = "ééééééééééééééé";
        let events = vec![
            event(1, EV_CHECKED, json!({"round": 1, "commit": odd})),
            event(
                2,
                EV_ROUND,
                json!({"round": 1, "verdict": "approved",
                "approved": {"commit": odd, "reviewers": 1}}),
            ),
            event(3, EV_PUSHED, json!({"commit": odd})),
            event(4, EV_LANDED, json!({"pr": "u", "merge_commit": odd})),
        ];
        let record = from_events(&events, &item(Status::Queued));
        assert!(record.markdown.contains(&"é".repeat(12)));
        assert!(!record.markdown.contains(&"é".repeat(13)));
    }

    #[test]
    fn the_same_log_renders_the_same_markdown() {
        let events = log();
        let a = from_events(&events, &item(Status::Queued));
        let b = from_events(&events, &item(Status::Queued));
        assert_eq!(a.markdown.as_bytes(), b.markdown.as_bytes());
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
    }

    #[test]
    fn each_steps_account_is_listed_under_its_step() {
        let account = |seq, round, role: &str, reviewer: Option<u32>, text: &str| {
            event(
                seq,
                EV_ACCOUNT,
                json!({"round": round, "role": role, "reviewer": reviewer, "text": text,
                    "cut": false}),
            )
        };
        let mut events = log();
        // In log order: the plan's after `pool.planned`, the builder's and reviewer's in round
        // 1, the fixer's in round 2, the arbiter's before its `run.arbitrated`.
        events.insert(
            2,
            account(50, 0, "plan", None, "## Paths\n\n- src/parse.rs"),
        );
        events.insert(
            6,
            account(51, 1, "build", None, "## Result\n\nBuilt the parser."),
        );
        events.insert(
            12,
            event(
                52,
                EV_ACCOUNT,
                json!({"round": 1, "role": "review", "reviewer": 1,
                    "text": "Verdict: changes\n\n## Summary\n\nIt drops a line.", "cut": true,
                    "transcript": "not published"}),
            ),
        );
        events.insert(16, account(53, 2, "fix", None, "Fixed it."));
        events.insert(19, account(54, 2, "arbiter", None, "Verdict: answer"));
        // A malformed one is left out.
        events.push(event(55, EV_ACCOUNT, json!({"round": 1, "role": "build"})));
        let record = from_events(&events, &item(Status::Queued));
        let plan = record.plan.as_ref().unwrap();
        assert_eq!(
            plan.account.as_ref().unwrap().text,
            "## Paths\n\n- src/parse.rs"
        );
        let rounds = &record.runs[0].rounds;
        let first: Vec<(&str, Option<u32>, bool)> = rounds[0]
            .accounts
            .iter()
            .map(|a| (a.role.as_str(), a.reviewer, a.cut))
            .collect();
        assert_eq!(first, [("build", None, false), ("review", Some(1), true)]);
        assert_eq!(
            rounds[0].accounts[1].transcript.as_deref(),
            Some("not published")
        );
        assert_eq!(rounds[1].accounts[0].text, "Fixed it.");
        assert_eq!(
            record.arbiter[0].account.as_ref().unwrap().text,
            "Verdict: answer"
        );
        let md = &record.markdown;
        for part in [
            "### Account of the planner",
            "##### Account of the builder (build)",
            "> Built the parser.",
            "##### Account of reviewer 1 (review)",
            "> ## Summary",
            "(The account was cut to fit.)",
            "Transcript: not published",
            "##### Account of the builder (fix)",
            "### Account of the arbiter",
        ] {
            assert!(md.contains(part), "{part:?} missing from:\n{md}");
        }
        // A log without accounts (an older one, or `sessions = off`) shows none.
        let bare = from_events(&log(), &item(Status::Queued));
        assert!(bare.plan.unwrap().account.is_none());
        assert!(bare
            .runs
            .iter()
            .all(|r| r.rounds.iter().all(|r| r.accounts.is_empty())));
        assert!(!bare.markdown.contains("Account of"));
    }

    #[test]
    fn each_steps_transcript_is_linked_or_says_why_it_is_not_published() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let mut events = log();
        let seq = events.len() as u64 + 100;
        events.extend([
            event(
                seq,
                EV_TRANSCRIPT,
                json!({"round": 9, "role": "build", "reviewer": null, "published": true,
                    "path": "records/7/9-build.md", "commit": commit}),
            ),
            event(
                seq + 1,
                EV_ACCOUNT,
                json!({"round": 9, "role": "build", "reviewer": null, "text": "Built it.",
                    "cut": false}),
            ),
            // A reviewer whose transcript wasn't published, and that gave no account.
            event(
                seq + 2,
                EV_TRANSCRIPT,
                json!({"round": 9, "role": "review", "reviewer": 1, "published": false,
                    "reason": "pushing paja-records to origin failed: refused"}),
            ),
        ]);
        let record = from_events(&events, &item(Status::Active));
        let round = record
            .runs
            .iter()
            .flat_map(|r| &r.rounds)
            .find(|r| r.round == 9)
            .unwrap();
        let link = format!("https://github.com/acme/app/blob/{commit}/records/7/9-build.md");
        assert_eq!(round.transcripts.len(), 2);
        assert_eq!(round.transcripts[0].link.as_deref(), Some(link.as_str()));
        assert!(!round.transcripts[1].published);
        assert_eq!(
            round.accounts[0].transcript.as_deref(),
            Some(format!("[records/7/9-build.md]({link})").as_str())
        );
        let md = &record.markdown;
        for part in [
            "##### Account of the builder (build)".to_string(),
            format!("Transcript: [records/7/9-build.md]({link})"),
            "##### Transcript of reviewer 1 (review)".to_string(),
            "Transcript: not published (pushing paja-records to origin failed: refused)"
                .to_string(),
        ] {
            assert!(md.contains(&part), "{part:?} missing from:\n{md}");
        }
        // Without an issue URL that names the repository, the file and commit are named.
        let mut elsewhere = item(Status::Active);
        elsewhere.url = "https://example.com/7".to_string();
        let record = from_events(&events, &elsewhere);
        assert!(
            record
                .markdown
                .contains("Transcript: `records/7/9-build.md` at `0123456789ab` on `paja-records`"),
            "{}",
            record.markdown
        );
        assert_eq!(
            blob_link("https://github.com/a/b/issues/1", "abc", "x y.md"),
            None
        );
    }

    #[test]
    fn a_drafted_spec_and_a_failed_worker_are_shown() {
        let mut events = log();
        events.push(Event {
            v: 1,
            seq: 40,
            ts_ms: 40_000,
            kind: EV_DRAFTED.to_string(),
            data: json!({"repo": "acme/app", "said": "a parser", "title": "Add a parser"}),
        });
        events.push(event(
            41,
            EV_POOL_WORKER,
            json!({"worker": 2, "stage": "done", "outcome": "error", "error": "it broke"}),
        ));
        let record = from_events(&events, &item(Status::Queued));
        assert!(record.spec.drafted);
        assert!(record.markdown.contains("Drafted with `paja work draft`."));
        assert!(record.markdown.contains("- Worker 2 error: it broke"));
    }
}
