//! Owns the arbiter and `paja work discuss`. Before Mestari escalates, one fresh read-only agent
//! session reads the escalation and either answers it (any technical question: the issue, the
//! code and the repository's rules decide it) or sharpens the question for the person, who is
//! asked only what is theirs to decide. An answer that may change a test or a check stands only
//! once a second arbiter agrees (`second.rs`); the limits on how often it answers are enforced
//! here, in code, not only in its prompt.
//!
//! Used by: `mod`, `spec`, `survey`.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::agent::{discard, start_sandbox, ClaudeCode};
use super::builder::answers;
use super::decide::Ask;
use super::land::escalated;
use super::progress::progress;
use super::session::{stopped, Access, Agent, Answer, Request};
use super::vcs::{fetch_tip, git};
use super::{
    clip, is_tampered, models_on, record_account, record_step, records, stop_point, Account,
    Models, RunReport, Scene, Sessions,
};
use crate::ahjo::{self, CreateOptions};
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};
use crate::run::{Arbitrated, RulingVerdict, RunEvent, StepUsage, EV_ROUND};

mod guards;
mod second;
mod touches;

/// The arbiter's own verdict, as its schema shapes it.
#[derive(Debug, Deserialize)]
struct Ruling {
    verdict: RulingVerdict,
    /// The decision, when the verdict is [`RulingVerdict::Answer`].
    #[serde(default)]
    answer: String,
    /// Why it decided so.
    #[serde(default)]
    reason: String,
    /// The question for the person, when the verdict is [`RulingVerdict::Escalate`].
    #[serde(default)]
    question: String,
    /// Two to four options for the person to choose from.
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    recommendation: String,
    /// Which of `options` it recommends, counted from 1.
    #[serde(default)]
    recommended: Option<usize>,
    /// The item in a sentence or two, for the person.
    #[serde(default)]
    about: String,
    /// What the rounds did and why they stopped, for the person.
    #[serde(default)]
    happened: String,
    /// The arbiter's own flag: whether its answer changes, drops, skips or relaxes a test or a
    /// check. An answer without it gets a second arbiter, so a missing flag never reads as "no".
    #[serde(default)]
    weakens_a_check: Option<bool>,
}

/// The most answers the arbiter gives one item, so an item that keeps escalating reaches the
/// person.
const MAX_ARBITER_ANSWERS: usize = 3;

/// Why the arbiter's earlier answers on this item rule out another: it answers each question at
/// most once, word for word, which stops a repeat of Paja's own fixed-text escalations (a second
/// turn limit, CI that never reports); a question an agent rewords gets a new answer, so
/// [`MAX_ARBITER_ANSWERS`] in all is what bounds that.
fn past_answers_rule(answers: &[jono::Answer], question: &str) -> Option<String> {
    let mine: Vec<_> = answers.iter().filter(|a| a.by_arbiter()).collect();
    if mine
        .iter()
        .any(|a| a.question.as_deref().map(str::trim) == Some(question.trim()))
    {
        return Some(
            "the arbiter already answered this question once, and it answers each question at \
             most once"
                .into(),
        );
    }
    if mine.len() >= MAX_ARBITER_ANSWERS {
        return Some(format!(
            "the arbiter already answered this item {} times, and it answers at most \
             {MAX_ARBITER_ANSWERS} times an item",
            mine.len()
        ));
    }
    None
}

/// Why Mestari won't let the arbiter answer this escalation, if it won't: only when the item
/// keeps escalating ([`past_answers_rule`]) or the answer is empty. What the answer is about
/// never keeps the person in; an answer that may change a test or a check gets a second
/// arbiter instead (`second.rs`).
fn overruled(scene: &Scene, question: &str, ruling: &Ruling) -> Option<String> {
    if let Some(why) = past_answers_rule(&scene.item.answers, question) {
        return Some(why);
    }
    if ruling.answer.trim().is_empty() {
        return Some("the arbiter gave no answer".into());
    }
    None
}

/// What every arbiter of an escalation reads first: the issue, its answers, the question, what
/// led to it and the diff stat of the change so far.
fn the_case(scene: &Scene, question: &str, context: &str) -> String {
    let item = scene.item;
    let range = format!("{}...HEAD", scene.base);
    let stat = git(
        &scene.env.path,
        &["diff", "--stat", "--no-ext-diff", &range],
    )
    .unwrap_or_default();
    let context = if context.trim().is_empty() {
        String::new()
    } else {
        format!("\nWhat led to it:\n\n{context}\n")
    };
    format!(
        "Issue #{number}: {title}\n\n{body}\n{answers}\n\
         Paja is about to ask the person this:\n\n{question}\n{context}\n\
         Diff stat of the change so far (`git diff {range}`):\n\n{stat}\n\n",
        number = item.number,
        title = item.title,
        body = item.body,
        answers = answers(item),
    )
}

/// What the person may be asked, and what never: the same for both arbiters.
const PERSONS_SHARE: &str = "Paja is a software factory: agents decide every technical \
     question, and the person is asked only what is theirs, the product's intent. A test, a \
     check, CI configuration, a guard file, a merge conflict or a failing build is never a \
     reason on its own to ask the person. A change that touches the safety boundary \
     (`.paja/boundary`) waits for the person at its merge whatever you answer, so that is no \
     reason to escalate either. Escalate only for: a product or domain choice the issue, the \
     code and the rules leave open; anything that changes the issue's intent or scope beyond \
     what it says; secrets or credentials; actions outside the repository; a question that asks \
     for the person's preference. The repository's own rules on tests and checks in CLAUDE.md \
     hold over anything below: where they keep a failing test out of the change that fixes it, \
     the answer fixes the code, not the test.";

/// How an arbiter that escalates writes the person's question.
const FOR_THE_PERSON: &str = "With `escalate`, give the person a better question, written for \
     someone who hasn't followed the run: `about` (what the item is, in one or two sentences), \
     `happened` (what the rounds did and why they stopped here, and why you couldn't settle \
     it), `question` (what is undecided, in plain words, and why it is the person's), two to \
     four `options`, each an answer the person could send as it is, `recommended` (the number \
     of the option you recommend, from 1) and `recommendation` (why), so they can answer in one \
     click. Never copy secrets or run output into any of it, since Paja may post it on the \
     public issue.";

/// What the arbiter is asked, after [`the_case`].
fn arbiter_prompt(case: &str) -> String {
    format!(
        "{case}You are Paja's arbiter. You did not write this change. {PERSONS_SHARE} You are \
         read-only: you can't change files, merge or write to GitHub, and Bash is limited to \
         read-only local git. The CLAUDE.md in your system prompt is the default branch's \
         copy.\n\n\
         Verdict `answer` with the decision in `answer` and your reasons in `reason` for every \
         question an agent can settle from the issue, the diff, the code and the repository's \
         rules: a reviewer split, a scope or wording call the rules decide (such as `Part of` \
         versus `Closes` for a bundle issue), a builder question, one more round after a \
         failure that can be retried (a turn limit, a flaky check), how to fix a failing test or \
         check, or whether a test, a check or CI configuration should change. A test changes \
         only where the behaviour it pins changes as the issue asks, or where it is wrong; \
         never to let a change pass that breaks what the issue or the existing behaviour needs. \
         Write the answer as an instruction to the builder, and leave out what it doesn't \
         change. Set `weakens_a_check` to true when the answer would change, drop, skip or \
         relax any test, assertion, check command, CI configuration or the hook's rules, in \
         whatever words, and to false only when it leaves every one as it is: with true, or \
         with an answer that names weakening a check in any way, a second arbiter reads your \
         answer before it stands.\n\n\
         Verdict `escalate` only for what is the person's, as above. {FOR_THE_PERSON}\n"
    )
}

/// The question the person is asked when the arbiter sharpened it: its question, the options
/// and the recommendation. None when it gave no question, so the raw one stands.
fn sharpened(ruling: &Ruling) -> Option<String> {
    if ruling.question.trim().is_empty() {
        return None;
    }
    let mut text = format!(
        "Paja's arbiter looked at this first and couldn't settle it.\n\n{}",
        ruling.question.trim()
    );
    let options: Vec<&str> = ruling
        .options
        .iter()
        .map(|o| o.trim())
        .filter(|o| !o.is_empty())
        .take(4)
        .collect();
    if !options.is_empty() {
        text.push_str("\n\nOptions:");
        for (i, option) in options.iter().enumerate() {
            text.push_str(&format!("\n{}. {option}", i + 1));
        }
    }
    if !ruling.recommendation.trim().is_empty() {
        text.push_str(&format!(
            "\n\nRecommendation: {}",
            ruling.recommendation.trim()
        ));
    }
    Some(text)
}

/// How much of the issue's first paragraph a brief's `about` keeps.
const ABOUT_CHARS: usize = 300;
/// How much of what led to an escalation a brief's `happened` keeps when Mestari writes it.
const HAPPENED_CHARS: usize = 1500;

/// The start of `text`, cut at a word to at most `max` characters, with `…` when it was longer.
fn lead(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(at) if at > cut.len() / 2 => &cut[..at],
        _ => &cut,
    };
    format!("{}…", cut.trim_end())
}

/// The [`jono::Brief`] the person reads for an escalation: the arbiter's parts where it wrote
/// them, else what Mestari knows (the issue, what led to the question, the question itself).
/// `overruled` is why Mestari refused the arbiter's answer, when it did.
fn brief(
    item: &WorkItem,
    ruling: Option<&Ruling>,
    question: &str,
    context: &str,
    round: u32,
    overruled: Option<&str>,
) -> jono::Brief {
    let given = |pick: fn(&Ruling) -> &str| {
        ruling
            .map(pick)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let about = given(|r| &r.about).unwrap_or_else(|| {
        // The body's first paragraph of text, heading lines left out.
        let text: Vec<&str> = item
            .body
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .collect();
        let first = text
            .split(|l| l.is_empty())
            .map(|p| p.join(" "))
            .find(|p| !p.is_empty())
            .unwrap_or_default();
        let first = lead(&first, ABOUT_CHARS);
        if first.is_empty() {
            format!("#{}: {}", item.number, item.title.trim_end())
        } else {
            let stop = if item.title.trim_end().ends_with(['.', '?', '!']) {
                ""
            } else {
                "."
            };
            format!("#{}: {}{stop} {first}", item.number, item.title.trim_end())
        }
    });
    let mut happened = given(|r| &r.happened).unwrap_or_else(|| {
        let rounds = if round == 1 {
            "1 round".to_string()
        } else {
            format!("{round} rounds")
        };
        if context.trim().is_empty() {
            format!("Paja ran {rounds} on it and stopped on the question below.")
        } else {
            format!(
                "Paja ran {rounds} on it and stopped here:\n\n{}",
                lead(context.trim(), HAPPENED_CHARS)
            )
        }
    });
    if let Some(why) = overruled {
        happened.push_str(&format!(
            "\n\nMestari couldn't let the arbiters' answer stand, so a person decides: {why}."
        ));
    } else if ruling.is_none() {
        happened.push_str("\n\nMestari's arbiter couldn't read it, so this comes to you as asked.");
    }
    // The recommended option is named by its place among the arbiter's options as given, so
    // it is found before blank ones are dropped.
    let given_options = ruling.map(|r| r.options.as_slice()).unwrap_or_default();
    let pick = ruling
        .and_then(|r| r.recommended)
        .and_then(|n| n.checked_sub(1));
    let mut options = Vec::new();
    let mut recommended = None;
    for (at, option) in given_options.iter().enumerate() {
        let option = option.trim();
        if option.is_empty() || options.len() == 4 {
            continue;
        }
        if pick == Some(at) {
            recommended = Some(options.len());
        }
        options.push(option.to_string());
    }
    jono::Brief {
        about,
        happened,
        decision: given(|r| &r.question).unwrap_or_else(|| question.trim().to_string()),
        options,
        recommended,
        why: given(|r| &r.recommendation).unwrap_or_default(),
    }
}

/// The brief for an escalation the arbiter can't read (say a usage limit stopped the run): what
/// Mestari knows, with `context` as what happened.
pub(super) fn own_brief(item: &WorkItem, question: &str, context: &str, round: u32) -> jono::Brief {
    let mut own = brief(item, None, question, context, round, None);
    own.happened = context.trim().to_string();
    own
}

/// Run the arbiter on an escalation. Err only for what must stop the run (tampering, Ctrl-C);
/// an agent that fails or gives no verdict is no reason to hold the person's question back.
/// `seat` is `Some(2)` for the second arbiter (`second.rs`): it reuses the transcript's
/// `reviewer` and `reviewers` fields, so its transcript is `records/N/R-arbiter-2.md` (headed
/// `- Reviewer: 2`), kept apart from the first one's; its `run.step` is a plain arbiter step.
fn consult(
    scene: &Scene,
    prompt: &str,
    round: u32,
    seat: Option<u32>,
) -> Result<Option<(Option<Ruling>, StepUsage, String)>> {
    let schema = json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": RulingVerdict::SCHEMA},
            "answer": {"type": "string"},
            "reason": {"type": "string"},
            "question": {"type": "string"},
            "options": {"type": "array", "items": {"type": "string"}},
            "recommendation": {"type": "string"},
            "recommended": {"type": "integer", "minimum": 1},
            "about": {"type": "string"},
            "happened": {"type": "string"},
            "weakens_a_check": {"type": "boolean"}
        },
        "required": ["verdict", "weakens_a_check"]
    });
    record_step(scene, round, "arbiter", None, None)?;
    let (env, base, models) = (scene.env, scene.base, scene.models);
    let request = Request::new(env, base, models, "arbiter", prompt, Access::Read).schema(&schema);
    let out = scene.agent.run(&request).and_then(Answer::finished);
    // With `sessions = full`, the arbiter's session is published like any other step's, however
    // it ended.
    if scene.open == Sessions::Full {
        records::publish_step(
            scene.home,
            scene.repo,
            &scene.env.path,
            &records::Step {
                item: scene.item,
                round,
                role: "arbiter",
                reviewer: seat,
                reviewers: seat,
                model: scene.models.chosen("arbiter").map(|c| c.model.clone()),
            },
            out.as_ref().err().is_some_and(is_tampered),
        );
    }
    let out = match out {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => {
            stop_point()?;
            progress(&format!(
                "the arbiter couldn't run ({err:#}); asking the person directly"
            ));
            return Ok(None);
        }
    };
    // Its spend counts as the `arbiter` role in `paja usage`, kept in `run.arbitrated`.
    let used = out.spent.clone().unwrap_or_default();
    let ruling = out.output::<Ruling>().and_then(Result::ok);
    if ruling.is_none() {
        progress("the arbiter gave no usable verdict; asking the person directly");
    }
    Ok(Some((ruling, used, out.text)))
}

/// The arbiter's own account: its verdict, its reasoning, and its answer or the question it put
/// to the person, with why Mestari overruled an answer. Without a usable verdict, what it said.
fn arbiter_account(
    ruling: Option<&Ruling>,
    said: &str,
    asked: Option<&str>,
    overruled: Option<&str>,
) -> String {
    let Some(ruling) = ruling else {
        let said = said.trim();
        return if said.is_empty() {
            "The arbiter gave no usable verdict.".to_string()
        } else {
            format!("The arbiter gave no usable verdict. It said:\n\n{said}")
        };
    };
    let mut text = format!("Verdict: {}", ruling.verdict);
    let reason = ruling.reason.trim();
    if !reason.is_empty() {
        text.push_str(&format!("\n\n## Reasoning\n\n{reason}"));
    }
    let answer = ruling.answer.trim();
    if ruling.verdict.answers() && !answer.is_empty() {
        text.push_str(&format!("\n\n## Answer\n\n{answer}"));
    }
    if let Some(why) = overruled {
        text.push_str(&format!(
            "\n\n## Overruled\n\nMestari overruled the answer: {why}."
        ));
    }
    if let Some(asked) = asked.map(str::trim).filter(|a| !a.is_empty()) {
        text.push_str(&format!("\n\n## Question\n\n{asked}"));
    }
    text
}

/// Settle an escalation of the item, or take it to the person. `question` is what the person
/// would be asked, and `quoted` the part of it that reviewers or a check wrote (their summaries
/// or the last feedback), searched as `context` is; `context` is what led to it (the reviewers'
/// verdicts, say).
pub(super) fn settle(
    scene: &Scene,
    question: &str,
    quoted: &str,
    context: &str,
    round: u32,
) -> Result<RunReport> {
    let Scene {
        home,
        repo,
        env,
        item,
        models,
        ..
    } = *scene;
    // A merge that failed after the worktree was freed leaves the arbiter nothing to read.
    if !env.path.is_dir() {
        progress("the worktree is already freed, so the arbiter can't read the change");
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    }
    progress("the arbiter is reading the escalation");
    let case = the_case(scene, question, context);
    let Some((ruling, used, said)) = consult(scene, &arbiter_prompt(&case), round, None)? else {
        // The arbiter didn't run: nothing to record, the person is asked as before.
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    };
    let model = models.chosen("arbiter").map(|m| m.model.clone());
    let base = Arbitrated::new(&item.repo, item.number, round, model, used);

    let event = |e: Arbitrated| RunEvent::Arbitrated(e).record(home).map(drop);
    let Some(ruling) = ruling else {
        let text = arbiter_account(None, &said, None, None);
        record_account(scene, &Account::of(round, "arbiter", &text))?;
        event(Arbitrated {
            question: Some(clip(question)),
            ..base
        })?;
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    };
    let asked = second::Asked {
        case: &case,
        question,
        quoted,
        context,
        round,
    };
    let mut judged = second::judge(scene, &asked, ruling, said)?;
    let mut base = base;
    base.steps.extend(judged.more.iter().cloned());
    if let Some(err) = judged.stopped.take() {
        // The first arbiter's words and spend are kept before the run stops.
        record_account(scene, &Account::of(round, "arbiter", &judged.account(None)))?;
        event(Arbitrated {
            question: Some(clip(question)),
            overruled: Some(judged.refusal.clone()),
            ..base
        })?;
        return Err(err);
    }
    let (ruling, refusal) = (&judged.ruling, judged.refusal.as_deref());
    let account = |asked: Option<&str>| {
        let text = judged.account(asked);
        record_account(scene, &Account::of(round, "arbiter", &text))
    };
    if ruling.verdict.answers() && refusal.is_none() {
        account(None)?;
        let answer = ruling.answer.trim().to_string();
        event(Arbitrated {
            verdict: RulingVerdict::Answer,
            answer: Some(answer.clone()),
            reason: Some(clip(&ruling.reason)),
            ..base
        })?;
        return answered(scene, question, answer, &ruling.reason, round);
    }
    // To the person: the arbiter's sharper question when it has one, else the raw one (with
    // the reason when Mestari overruled an answer).
    let asked = match (refusal, sharpened(ruling)) {
        (None, Some(sharper)) => sharper,
        (None, None) => question.to_string(),
        (Some(why), sharper) => {
            progress(&format!("the arbiter's answer is overruled: {why}"));
            sharper.unwrap_or_else(|| {
                format!(
                    "{question}\n\n(Paja's arbiter looked at this first, but Mestari couldn't let \
                     the arbiters' answer stand, so a person decides: {why}.)"
                )
            })
        }
    };
    account(Some(&asked))?;
    event(Arbitrated {
        question: Some(clip(&asked)),
        overruled: Some(refusal.map(str::to_string)),
        ..base
    })?;
    let brief = brief(item, Some(ruling), question, context, round, refusal);
    escalated(home, repo, env, item, &asked, Some(&brief), round)
}

/// Record the arbiter's `answer` to `question` as the item's, queue the item again, free its
/// worktree and say so on the issue.
fn answered(
    scene: &Scene,
    question: &str,
    answer: String,
    reason: &str,
    round: u32,
) -> Result<RunReport> {
    let Scene {
        home,
        repo,
        env,
        item,
        ..
    } = *scene;
    jono::answer_by_arbiter(home, &item.repo, item.number, question, &answer)?;
    // The branch keeps the work; the worktree and its ports are freed, as for an escalation.
    let _ = ahjo::remove(home, &env.name, true);
    let said = comment_answer(home, repo, item, question, &answer, reason);
    progress(&match said {
        Ok(()) => format!(
            "the arbiter answered #{}: {}; it is queued again, and `paja work answer {} \
             \"<your answer>\"` overrides the answer",
            item.number,
            clip(&answer),
            item.number
        ),
        Err(err) => format!(
            "the arbiter answered #{} and it is queued again, but the comment on the issue \
             failed: {err:#}",
            item.number
        ),
    });
    Ok(RunReport::Arbitrated {
        number: item.number,
        answer,
        rounds: round,
    })
}

/// Ask the person at once with Mestari's own brief, recommending `ask.option` when there is one:
/// a question no agent can settle, so the arbiter is skipped.
pub(super) fn ask_person(scene: &Scene, round: u32, ask: Ask) -> Result<RunReport> {
    let mut brief = own_brief(scene.item, &ask.question, &ask.happened, round);
    if let Some(option) = ask.option {
        brief.options = vec![option];
        brief.recommended = Some(0);
    }
    let (home, repo, env, item) = (scene.home, scene.repo, scene.env, scene.item);
    escalated(home, repo, env, item, &ask.question, Some(&brief), round)
}

/// What a talk with Mestari about an escalated item returns: what the person said, Mestari's
/// reply, and the answer it drew from a direction, for the person to confirm.
#[derive(Debug, Serialize)]
pub struct Discussion {
    pub repo: String,
    pub number: u64,
    pub said: String,
    pub reply: String,
    /// The answer Mestari drew from a direction; null when the person only asked.
    pub answer: Option<String>,
    /// Claude Code's estimate of the reply's cost in US dollars, when it gave one.
    pub cost_usd: Option<f64>,
}

/// The most rounds of an item a talk is shown, the latest ones.
const TALK_ROUNDS: usize = 5;

/// Mestari's reply as its schema shapes it.
#[derive(Debug, Deserialize)]
struct Reply {
    reply: String,
    #[serde(default)]
    answer: String,
}

/// Talk the question escalated item `number` waits on through with Mestari: one fresh read-only
/// agent session that sees the item, its brief, its rounds, the change on its branch and the
/// talk so far, and replies to `text`. When `text` gives a direction, the reply carries the
/// answer it makes of it, which `paja work answer` sends. Recorded as `work.discussed`.
#[expect(clippy::too_many_lines, reason = "split: read, ask, record reply")]
pub fn discuss(home: &Home, repo: &Path, number: u64, text: &str) -> Result<Discussion> {
    let said = text.trim();
    if said.is_empty() {
        bail!("say something to Mestari about #{number}: a question, or what Paja should do");
    }
    let repo = std::path::absolute(repo)?;
    ahjo::ensure_untampered(home, &repo)?;
    let name = jono::repo_name(home, &repo)?;
    let Some(_lock) = home.try_talk_lock(&name, number)? else {
        bail!(
            "Mestari is still answering another message about #{number} of {name}; wait for \
             its reply, then say more"
        );
    };
    // One read of the log for the item, its rounds and the escalation the talk is about, so
    // they agree.
    let events = home.events().read_all()?;
    let item = jono::replay_repo(&events, &name)?
        .remove(&number)
        .with_context(|| {
            format!("{name} has no work item #{number}; `paja work list` shows the queue")
        })?;
    if item.status != Status::Escalated {
        bail!(
            "work item #{number} is {}, not escalated, so there is no question to talk through; \
             check `paja work show {number}`",
            item.status.as_str()
        );
    }
    let settings = super::repo_settings(home, &repo)?;
    let branch = settings.branch.as_str();
    let base = fetch_tip(&repo, branch).with_context(|| {
        format!(
            "fetching origin/{branch}; check the network and that `origin` is the GitHub \
             repository"
        )
    })?;
    let models = models_on(home, &item.repo, &repo, &base, branch)?;
    let rounds = rounds_of(&events, &item);
    // The escalation the talk is about: a reply that returns after it changed isn't kept.
    let about = jono::status_seq(&events, &name, number);
    // The item's branch, which an escalation keeps, holds the change so far.
    let work = format!("paja/{}", item.env_name());
    let kept = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{work}"),
        ],
    )
    .is_ok();
    let stat = if kept {
        git(
            &repo,
            &[
                "diff",
                "--stat",
                "--no-ext-diff",
                &format!("{base}...{work}"),
            ],
        )
        .unwrap_or_default()
    } else {
        String::new()
    };
    let prompt = talk_prompt(&item, &rounds, kept.then_some((&work, &stat)), &base, said);
    let _sandbox = crate::sandbox::enter(start_sandbox(home, &repo, &base)?);
    let model = models.chosen("arbiter").map(|m| m.model.clone());
    // A message without a reply still spent: recorded as failed, so `paja usage` counts it.
    let failed = |spent: Option<&StepUsage>, why: String| -> anyhow::Error {
        if let Some(used) = spent {
            let talked = jono::Talked::failed(said, model.clone(), used.clone());
            let _ = jono::discussed(home, &name, number, about, talked);
        }
        anyhow!(
            "Mestari couldn't reply about #{number}: {why}; say it again, or answer it yourself"
        )
    };
    let agent = ClaudeCode::new(home);
    let out = match talk_session(&agent, home, &repo, &base, &item, &models, &prompt) {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => {
            let spent = stopped(&err).and_then(|answer| answer.spent.as_ref());
            return Err(failed(spent, format!("{err:#}")));
        }
    };
    let used = out.spent.clone().unwrap_or_default();
    let Some(reply) = out
        .output::<Reply>()
        .and_then(Result::ok)
        .filter(|r| !r.reply.trim().is_empty())
    else {
        return Err(failed(Some(&used), "it gave no reply".to_string()));
    };
    let answer = Some(reply.answer.trim().to_string()).filter(|a| !a.is_empty());
    let cost_usd = used.cost_usd;
    let replied = jono::Reply {
        reply: reply.reply.trim().to_string(),
        answer: answer.clone(),
    };
    let talked = jono::Talked::replied(said, replied, model.clone(), used.clone());
    let kept = jono::discussed(home, &name, number, about, talked);
    if let Err(err) = kept {
        // A reply about a question no longer asked isn't kept, but what it spent is. Any other
        // error may come after the record was written, so nothing more is recorded then.
        if err.downcast_ref::<jono::NotKept>().is_none() {
            return Err(err);
        }
        let talked = jono::Talked::failed(said, model, used);
        let _ = jono::discussed(home, &name, number, about, talked);
        return Err(err);
    }
    Ok(Discussion {
        repo: name,
        number,
        said: said.to_string(),
        reply: reply.reply.trim().to_string(),
        answer,
        cost_usd,
    })
}

/// The latest rounds of the item, as lines `round N: verdict: detail`.
fn rounds_of(events: &[crate::events::Event], item: &WorkItem) -> Vec<String> {
    let legacy = jono::legacy_repo(events, &item.repo);
    let mut lines: Vec<String> = events
        .iter()
        .filter(|e| e.kind == EV_ROUND && jono::event_repo(e, legacy) == item.repo)
        .filter(|e| e.data["number"].as_u64() == Some(item.number))
        .map(|e| {
            let detail = e.data["detail"].as_str().unwrap_or("").trim();
            format!(
                "round {}: {}{}",
                e.data["round"].as_u64().unwrap_or(0),
                e.data["verdict"].as_str().unwrap_or("?"),
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", lead(detail, HAPPENED_CHARS))
                }
            )
        })
        .collect();
    let skip = lines.len().saturating_sub(TALK_ROUNDS);
    lines.drain(..skip);
    lines
}

/// What Mestari is asked in a talk. It carries the marker the smoke tests' fake `claude` looks
/// for.
fn talk_prompt(
    item: &WorkItem,
    rounds: &[String],
    change: Option<(&String, &String)>,
    base: &str,
    said: &str,
) -> String {
    let mut text = format!(
        "PAJA-TALK. You are Mestari, Paja's orchestrator. Paja stopped work item #{number} to ask \
         the person a question, and the person is talking it through with you. You are \
         read-only: you can't change files, merge or write to GitHub, and Bash is limited to \
         read-only local git. The checkout is the default branch.\n\n\
         Issue #{number}: {title}\n\n{body}\n{answers}",
        number = item.number,
        title = item.title,
        body = item.body,
        answers = answers(item),
    );
    match &item.brief {
        Some(brief) => {
            text.push_str("\nWhat Paja told the person:\n\n");
            text.push_str(&brief.describe());
            text.push('\n');
        }
        None => {
            text.push_str(&format!(
                "\nThe question:\n\n{}\n",
                item.note.as_deref().unwrap_or("")
            ));
        }
    }
    if !rounds.is_empty() {
        text.push_str("\nThe latest rounds:\n\n");
        for line in rounds {
            text.push_str(line);
            text.push('\n');
        }
    }
    match change {
        Some((work, stat)) => text.push_str(&format!(
            "\nThe change so far is on branch `{work}`; read it with `git diff {base}...{work}` \
             or `git show {work}:<path>`. Its diff stat:\n\n{stat}\n"
        )),
        None => text.push_str("\nNo branch of the change is kept.\n"),
    }
    if !item.talk.is_empty() {
        text.push_str("\nThe talk so far:\n");
        for talk in &item.talk {
            text.push_str(&format!(
                "\nPerson: {}\nMestari: {}\n",
                talk.said, talk.reply
            ));
            if let Some(answer) = &talk.answer {
                text.push_str(&format!("(answer offered: {answer})\n"));
            }
        }
    }
    text.push_str(&format!(
        "\nThe person now says:\n\n{said}\n\n\
         Reply in `reply`, in plain words for someone who hasn't followed the run, in a few \
         short paragraphs at most: answer what they ask, from the issue, the change and the \
         repository's rules, and say plainly what you don't know. When they tell you what Paja \
         should do, also write that in `answer`, as the answer to the question, an instruction \
         to the builder that the person confirms before it is sent; leave `answer` empty when \
         they only ask. Never decide for them, and never copy secrets or run output into either \
         field.\n"
    ));
    text
}

/// Run Mestari's talk session in a checkout of the default branch of its own, removed after.
fn talk_session(
    agent: &dyn Agent,
    home: &Home,
    repo: &Path,
    base: &str,
    item: &WorkItem,
    models: &Models,
    prompt: &str,
) -> Result<Answer> {
    let name = jono::env_name_for(&item.repo, &format!("talk-{}", item.number));
    let branch = format!("refs/heads/paja/{name}");
    let env = match ahjo::get(home, &name) {
        Ok(env) if !ahjo::belongs_to(home, &env, repo)? => bail!(
            "environment {name} belongs to the repository at {}, not {}; two repositories got \
             the same talk name, so remove it with `paja env remove {name}` if it is stale",
            env.repo.display(),
            repo.display()
        ),
        Ok(env) => env,
        Err(_) => {
            let left = git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_ok();
            ahjo::create(
                home,
                CreateOptions {
                    name: &name,
                    repo,
                    base: if left { None } else { Some(base) },
                },
            )?
        }
    };
    let result = (|| {
        discard(&env, base)?;
        let schema = json!({
            "type": "object",
            "properties": {
                "reply": {"type": "string"},
                "answer": {"type": "string"}
            },
            "required": ["reply"]
        });
        let request = Request::new(&env, base, models, "arbiter", prompt, Access::Read)
            .step("discuss", None)
            .schema(&schema);
        agent.run(&request)?.finished()
    })();
    if !matches!(&result, Err(err) if is_tampered(err)) {
        // The talk's checkout holds nothing: removed, so the next message starts fresh.
        if ahjo::remove(home, &name, true).is_ok() {
            let _ = git(repo, &["branch", "-q", "-D", &format!("paja/{name}")]);
        }
    }
    result
}

/// Say on the issue what the arbiter decided and why, and how to override it. The text can quote
/// CI logs or review text, so it is redacted first: the issue is public.
fn comment_answer(
    home: &Home,
    repo: &Path,
    item: &WorkItem,
    question: &str,
    answer: &str,
    reason: &str,
) -> Result<()> {
    let public = |text: &str| {
        crate::comment::redact_for_comment(text, repo, home.root(), crate::comment::QUOTED_CHARS)
    };
    let (answer, reason) = (public(answer), public(reason));
    let why = if reason.trim().is_empty() {
        String::new()
    } else {
        format!("\n\nWhy: {}", reason.trim())
    };
    let body = format!(
        "**Paja's arbiter answered this instead of asking you.**\n\nThe question was:\n\n{}\n\n\
         Decided: {answer}{why}\n\nThe item is queued again with that answer. To decide \
         otherwise before the next run, answer with `paja work answer {n} \"<your answer>\"`.",
        public(question),
        n = item.number
    );
    super::comment_on(home, repo, item.number, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ruling(question: &str, options: &[&str], recommendation: &str) -> Ruling {
        Ruling {
            verdict: RulingVerdict::Escalate,
            answer: String::new(),
            reason: String::new(),
            question: question.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            recommendation: recommendation.into(),
            recommended: None,
            about: String::new(),
            happened: String::new(),
            weakens_a_check: None,
        }
    }

    #[test]
    fn the_arbiter_answers_each_new_question_up_to_its_limit() {
        let by = |q: Option<&str>, arbiter: bool| jono::Answer {
            question: q.map(str::to_string),
            answer: "a".into(),
            by: arbiter.then(|| jono::BY_ARBITER.to_string()),
        };
        assert_eq!(past_answers_rule(&[], "Which API?"), None);
        // A person's answers don't count against the arbiter.
        let people = vec![by(Some("Which API?"), false); 5];
        assert_eq!(past_answers_rule(&people, "Which API?"), None);
        let once = [by(Some("Which API?"), true)];
        assert!(past_answers_rule(&once, " Which API?\n")
            .unwrap()
            .contains("this question once"));
        assert_eq!(past_answers_rule(&once, "Which DB?"), None);
        let twice = [by(Some("Which API?"), true), by(None, true)];
        assert_eq!(past_answers_rule(&twice, "Which DB?"), None);
        let full = [
            by(Some("Which API?"), true),
            by(Some("Which DB?"), true),
            by(Some("Which cache?"), true),
        ];
        let why = past_answers_rule(&full, "Which queue?").unwrap();
        assert!(why.contains("3 times"), "{why}");
    }

    #[test]
    fn the_brief_takes_the_arbiters_parts_and_its_recommended_option() {
        let item = crate::mestari::tests::work_item("acme/app", 7);
        let mut r = ruling(
            "Which API?",
            &[" REST ", "", "GraphQL"],
            "REST is what the issue names",
        );
        r.about = "Adds an export.".into();
        r.happened = "Two reviewers disagreed on the API.".into();
        r.recommended = Some(1);
        let b = brief(&item, Some(&r), "raw question", "", 2, None);
        assert_eq!(b.about, "Adds an export.");
        assert_eq!(b.happened, "Two reviewers disagreed on the API.");
        assert_eq!(b.decision, "Which API?");
        assert_eq!(b.options, ["REST", "GraphQL"]);
        assert_eq!(b.recommended, Some(0));
        assert_eq!(b.why, "REST is what the issue names");
        // The number counts the options as given, blank ones too.
        r.recommended = Some(3);
        assert_eq!(
            brief(&item, Some(&r), "q", "", 2, None).recommended,
            Some(1)
        );
        // A number past the options, or naming a blank one, recommends none.
        r.recommended = Some(4);
        assert_eq!(brief(&item, Some(&r), "q", "", 2, None).recommended, None);
        r.recommended = Some(2);
        assert_eq!(brief(&item, Some(&r), "q", "", 2, None).recommended, None);
    }

    #[test]
    fn without_the_arbiter_mestari_writes_the_brief_from_what_it_knows() {
        let mut item = crate::mestari::tests::work_item("acme/app", 7);
        item.title = "Export CSV".into();
        item.body = "## Goal\n\nLet people download the table.\n\nMore.".into();
        let b = brief(&item, None, "  CI did not report.  ", "", 1, None);
        assert_eq!(b.about, "#7: Export CSV. Let people download the table.");
        let mut asked = item.clone();
        asked.title = "Export CSV?".into();
        let about = brief(&asked, None, "q", "", 1, None).about;
        assert_eq!(about, "#7: Export CSV? Let people download the table.");
        // A heading right above the text, and a long paragraph, keep the text's start.
        item.body = format!("## Goal\nLet people {}", "download it ".repeat(40));
        let about = brief(&item, None, "q", "", 1, None).about;
        assert!(
            about.starts_with("#7: Export CSV. Let people download"),
            "{about}"
        );
        assert!(
            about.ends_with('…') && about.chars().count() < 340,
            "{about}"
        );
        item.body = "## Goal\n\nLet people download the table.\n\nMore.".into();
        assert!(
            b.happened.starts_with("Paja ran 1 round on it"),
            "{}",
            b.happened
        );
        assert!(b.happened.contains("couldn't read it"), "{}", b.happened);
        assert_eq!(b.decision, "CI did not report.");
        assert!(b.options.is_empty() && b.recommended.is_none());
        // An overruled answer says why it comes to the person.
        let r = Ruling {
            verdict: RulingVerdict::Answer,
            ..ruling("", &[], "")
        };
        let b = brief(
            &item,
            Some(&r),
            "q",
            "the reviewers split",
            3,
            Some("the arbiter gave no answer"),
        );
        assert!(b.happened.contains("3 rounds"), "{}", b.happened);
        assert!(b.happened.contains("the reviewers split"), "{}", b.happened);
        assert!(
            b.happened
                .ends_with("a person decides: the arbiter gave no answer."),
            "{}",
            b.happened
        );
    }

    #[test]
    fn the_arbiter_runs_on_the_review_model_unless_it_has_a_line() {
        let models = Models::parse("review opus high\n").unwrap();
        assert_eq!(models.chosen("arbiter"), models.roles.get("review"));
        assert!(models.args("arbiter").contains(&"opus".to_string()));
        let own = Models::parse("review opus\narbiter sonnet\n").unwrap();
        assert_eq!(own.chosen("arbiter").unwrap().model, "sonnet");
        assert_eq!(Models::default().chosen("arbiter"), None);
    }

    #[test]
    fn a_sharper_question_lists_at_most_four_options_and_a_recommendation() {
        let r = ruling("Which?", &["a", " ", "b", "c", "d", "e"], "b");
        let text = sharpened(&r).unwrap();
        assert!(text.contains("Which?"), "{text}");
        assert!(text.contains("1. a\n2. b\n3. c\n4. d"), "{text}");
        assert!(!text.contains("e\n") && !text.contains("5."), "{text}");
        assert!(text.contains("Recommendation: b"), "{text}");
        assert_eq!(sharpened(&ruling("  ", &["a"], "a")), None);
    }
}
