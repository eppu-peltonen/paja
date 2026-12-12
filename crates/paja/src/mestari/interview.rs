//! Owns Mestari's planning interview for a new project (`paja project start`, `answer`, `show`
//! and `make`): before a project is made, Mestari asks the person rounds of product, intent and
//! preference questions, each with a recommended answer, settles what their spec file already
//! answers, and ends with a plan, which the person makes or sends back with a note. A preference
//! question asks whether the person prefers a technology for one part the product needs; the
//! person's preference wins in the plan, and every other technical choice is Mestari's own.
//!
//! The interview lives only in the event log (`interview.started`, `interview.asked`,
//! `interview.answered`, `interview.planned`, `interview.made`, `interview.filed`,
//! `interview.plan_filed`, `interview.connected`), replayed into a [`tree::Tree`]; the pure [`tree::next`] decides each
//! step. Each round and the plan are one fresh agent session on the `interview` role, with no
//! tools and no repository, on the host without credentials. A step whose agent fails or is
//! refused records nothing but what it spent. The plan's shape and its Markdown are this
//! module's; writing the project and filing its issues are `init`'s.
//!
//! Used by: `init`, which checks the project's name and folder before [`start`], makes the
//! project from [`ready`] and files the plan's issues from [`of_project`] on connect, and lists
//! the made projects still to connect from [`unconnected`]; `main` and `mcp` for [`answer`] and
//! [`show`].

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use super::detect::in_scratch;
use super::session::{stopped, Access, Agent, Request};
use super::usage::window_nearly_used;
use super::{format_utc, progress, ClaudeCode, Models};
use crate::home::Home;
use crate::run::StepUsage;
use crate::sandbox::Sandbox;
use crate::settings::{latest_choice, RoleModel, Settings};
use answers::Given;
use prompt::{PlanAnswer, RoundAnswer};
use tree::{next, recommendations, Answered, Asked, Next, Planned, Spec, Started, Tree};

mod answers;
mod filing;
mod make;
mod milestones;
mod plan;
mod prompt;
#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod tests;
mod tree;

pub use filing::{
    connected, file_next_milestone, of_project, unconnected, NextMilestone, PlanIssues, Unconnected,
};
pub use make::{made, plan_markdown, ready, revise, Ready};
pub use milestones::FiledIssue;
pub use plan::{ItemRef, Milestone, Plan, PlannedIssue};
pub use tree::{
    By, Decision, Kind, Question, Round, SpecAnswer, EV_ANSWERED, EV_ASKED, EV_MADE, EV_PLANNED,
    EV_STARTED, MAX_ROUNDS, ROUND_QUESTIONS,
};

/// The `.paja/models` role the interview's agent runs as.
pub const ROLE: &str = "interview";
/// The model the interview runs on when the person chose none.
const DEFAULT_MODEL: &str = "opus";
/// The longest spec file the interview takes, in characters.
pub const MAX_SPEC_CHARS: usize = 60_000;
/// The longest `--about`, in characters: a few words, not a spec.
const MAX_ABOUT_CHARS: usize = 8_000;
/// The most preferences, and the longest one, in characters.
const MAX_PREFER: usize = 10;
const MAX_PREFER_CHARS: usize = 100;

/// What `paja project start` gives, the name and the folder already checked by the rules
/// `paja init --new` uses.
#[derive(Debug, Clone, Copy)]
pub struct Start<'a> {
    pub name: &'a str,
    /// The project's folder, absolute.
    pub dir: &'a Path,
    pub about: Option<&'a str>,
    pub spec: Option<&'a Path>,
    pub prefer: &'a [String],
}

/// Where an interview stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// A round waits for the person's answers.
    Asking,
    /// A step stopped (its agent failed or was refused); answering `{}` goes on.
    Stopped,
    /// The plan is written.
    Planned,
    /// The planned project was made.
    Made,
}

/// An interview as `paja project start`, `answer` and `show` print it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Interview {
    pub name: String,
    pub dir: String,
    pub state: State,
    pub spec_answers: Vec<SpecAnswer>,
    /// What is settled, in the order it was, with who settled it.
    pub decisions: Vec<Decision>,
    /// The round open for the person's answers, while one is.
    pub round: Option<Round>,
    pub plan: Option<Plan>,
    /// What the interview's agents spent in US dollars, when every step said.
    pub cost_usd: Option<f64>,
}

/// Start an interview: record `interview.started` and run its first round. One interview per
/// folder and per name; a second is refused, naming the commands for the first.
pub fn start(home: &Home, start: Start) -> Result<Interview> {
    let started = started(&start)?;
    let id = {
        let lock = home.lock()?;
        let events = home.events().read_all()?;
        if let Some(name) = Tree::name_for_dir(&events, &started.dir) {
            bail!(
                "{} already has an interview, {name}; see it with `paja project show {name}` or \
                 go on with `paja project answer {name}`",
                started.dir
            );
        }
        let name = &started.name;
        if let Some(tree) = Tree::named(&events, name) {
            bail!(
                "an interview named {name} is already under way for {}; see it with `paja \
                 project show {name}` or go on with `paja project answer {name}`, or pick \
                 another name",
                tree.started.dir
            );
        }
        let data = serde_json::to_value(&started)?;
        home.events().append(&lock, EV_STARTED, data)?.seq
    };
    go_on(home, Tree::new(id, started))
}

/// Settle the open round of interview `name` with `answers` (see [`answers::parse`]), record
/// `interview.answered`, and run the next round, or write the plan when nothing is left open.
/// With no round open because a step stopped, empty answers (`{}`) go on.
pub fn answer(home: &Home, name: &str, answers: &Value) -> Result<Interview> {
    let given = answers::parse(answers)?;
    let tree = load(home, name)?;
    match next(&tree) {
        Next::Planned => bail!(
            "the interview {name} is over and its plan is written; see it with `paja project \
             show {name}`"
        ),
        Next::Ask(round) => answer_round(home, &tree, &round, &given)?,
        _ if !given.is_empty() => bail!(
            "interview {name} has no round open to answer: its last step stopped; go on with \
             `paja project answer {name}` and the answers `{{}}`"
        ),
        _ => {}
    }
    go_on(home, load(home, name)?)
}

/// Interview `name` as it stands, or with no name the one started last, read from the log only;
/// no agent runs.
pub fn show(home: &Home, name: Option<&str>) -> Result<Interview> {
    match name {
        Some(name) => Ok(view(&load(home, name)?)),
        None => newest(home)?.ok_or_else(|| {
            anyhow!(
                "no interview was started yet; start one with `paja project start <name> \
                 --about \"<what it is>\"`"
            )
        }),
    }
}

/// The interview started last, whatever its name, as it stands; None before any was started.
/// Paja Desk's New project reopens at it.
pub fn newest(home: &Home) -> Result<Option<Interview>> {
    Ok(Tree::newest(&home.events().read_all()?).map(|tree| view(&tree)))
}

fn answer_round(home: &Home, tree: &Tree, round: &Round, given: &Given) -> Result<()> {
    if given.is_empty() {
        let ids: Vec<&str> = round.questions.iter().map(|q| q.id.as_str()).collect();
        bail!(
            "answer at least one question of round {} ({}), or give \"rest\": \"recommend\" to \
             take Mestari's recommendations for the rest",
            round.number,
            ids.join(", ")
        );
    }
    let answered = Answered {
        interview: tree.id,
        round: round.number,
        settled: answers::settle(given, round, &tree.spec_answers)?,
        rest: given.rest,
    };
    record(home, tree, tree::EV_ANSWERED, &answered)
}

/// What `start` records, from what the person gave: the spec file read and checked here.
fn started(start: &Start) -> Result<Started> {
    let about = start.about.map(str::trim).filter(|a| !a.is_empty());
    if about.is_none() && start.spec.is_none() {
        bail!(
            "say what the project is: give --about \"<a few words>\", a spec with --spec \
             <file.md>, or both"
        );
    }
    if about.is_some_and(|a| a.chars().count() > MAX_ABOUT_CHARS) {
        bail!(
            "--about is longer than {MAX_ABOUT_CHARS} characters; that is a spec, so put it in a \
             file and give it with --spec <file.md>"
        );
    }
    let prefer: Vec<String> = start
        .prefer
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if prefer.len() > MAX_PREFER {
        bail!("give at most {MAX_PREFER} preferences (--prefer); keep the ones that matter most");
    }
    if let Some(long) = prefer.iter().find(|p| p.chars().count() > MAX_PREFER_CHARS) {
        bail!(
            "the preference {long:?} is longer than {MAX_PREFER_CHARS} characters; name a \
             language or framework"
        );
    }
    Ok(Started {
        name: start.name.to_string(),
        dir: start.dir.display().to_string(),
        about: about.map(str::to_string),
        spec: start.spec.map(read_spec).transpose()?,
        prefer,
    })
}

/// The spec file at `path`: refused when it can't be read, is empty, or is over
/// [`MAX_SPEC_CHARS`] characters.
fn read_spec(path: &Path) -> Result<Spec> {
    let text = std::fs::read_to_string(path).with_context(|| {
        format!(
            "reading the spec file {}; check the path, or leave --spec out and say what the \
             project is with --about",
            path.display()
        )
    })?;
    let count = text.chars().count();
    if count > MAX_SPEC_CHARS {
        bail!(
            "the spec file {} has {count} characters, over the {MAX_SPEC_CHARS} the interview \
             takes; cut it to what the product is for and what it does, and answer the rest in \
             the interview",
            path.display()
        );
    }
    if text.trim().is_empty() {
        bail!(
            "the spec file {} is empty; write the spec in it, or leave --spec out and use --about",
            path.display()
        );
    }
    Ok(Spec {
        file: path.display().to_string(),
        text,
    })
}

fn load(home: &Home, name: &str) -> Result<Tree> {
    Tree::named(&home.events().read_all()?, name).ok_or_else(|| {
        anyhow!(
            "there is no interview named {name}; start one with `paja project start {name} \
             --about \"<what it is>\"`"
        )
    })
}

/// Record `data` as a `kind` event of `tree`'s interview, under the home lock, unless another
/// step of the interview was recorded since `tree` was read.
fn record(home: &Home, tree: &Tree, kind: &str, data: &impl Serialize) -> Result<()> {
    let lock = home.lock()?;
    let name = &tree.started.name;
    let now = Tree::named(&home.events().read_all()?, name);
    if now.is_none_or(|now| now.id != tree.id || now.last_seq != tree.last_seq) {
        bail!(
            "the interview {name} went on meanwhile (another `paja project answer`?); see where \
             it is with `paja project show {name}`"
        );
    }
    home.events()
        .append(&lock, kind, serde_json::to_value(data)?)?;
    Ok(())
}

/// Record what a step that failed spent: not a step of the interview, so never refused.
fn record_spent(home: &Home, kind: &str, data: &impl Serialize) {
    if let (Ok(lock), Ok(data)) = (home.lock(), serde_json::to_value(data)) {
        let _ = home.events().append(&lock, kind, data);
    }
}

/// Run the interview's steps until the person is asked or the plan is written.
fn go_on(home: &Home, mut tree: Tree) -> Result<Interview> {
    loop {
        match next(&tree) {
            Next::Ask(_) | Next::Planned => return Ok(view(&tree)),
            Next::Propose(round) => propose(home, &tree, round)?,
            Next::SettleRest => {
                let answered = Answered {
                    interview: tree.id,
                    round: tree::settle_rest_round(&tree),
                    settled: recommendations(&tree),
                    rest: true,
                };
                record(home, &tree, tree::EV_ANSWERED, &answered)?;
            }
            Next::WritePlan => write_plan(home, &tree)?,
        }
        tree = load(home, &tree.started.name)?;
    }
}

fn propose(home: &Home, tree: &Tree, round: u32) -> Result<()> {
    let name = &tree.started.name;
    progress(&format!("project {name}: Mestari prepares round {round}"));
    let schema = prompt::round_schema();
    let failed = |spent: Option<StepUsage>| {
        let proposal = None;
        let asked = Asked {
            interview: tree.id,
            proposal,
            step: spent,
        };
        record_spent(home, tree::EV_ASKED, &asked);
    };
    let (answer, step) = run::<RoundAnswer>(home, &prompt::round_prompt(tree, round), &schema)
        .map_err(|stop| stop.recorded(failed, name, "ask the next round", &after_a_stop(name)))?;
    let asked = Asked {
        interview: tree.id,
        proposal: Some(prompt::proposal(tree, answer)),
        step: Some(step),
    };
    record(home, tree, tree::EV_ASKED, &asked)
}

fn write_plan(home: &Home, tree: &Tree) -> Result<()> {
    plan_step(home, tree, &prompt::plan_prompt(tree), None)
}

/// Have Mestari write the plan from `tree` as `prompt` asks, and record it: the plan, or a
/// revision of it that follows the person's `note`, the last of `tree`'s notes.
fn plan_step(home: &Home, tree: &Tree, prompt: &str, note: Option<&str>) -> Result<()> {
    let name = &tree.started.name;
    let (doing, what, again) = match note {
        None => ("writes", "write the plan", after_a_stop(name)),
        Some(_) => (
            "revises",
            "revise the plan",
            format!(
                "send the note again with `paja project make {name} --note \"<what to change>\"`"
            ),
        ),
    };
    progress(&format!("project {name}: Mestari {doing} the plan"));
    let failed = |spent: Option<StepUsage>| {
        let planned = Planned {
            interview: tree.id,
            plan: None,
            step: spent,
            note: None,
        };
        record_spent(home, tree::EV_PLANNED, &planned);
    };
    let schema = prompt::plan_schema();
    let (answer, step) = run::<PlanAnswer>(home, prompt, &schema)
        .map_err(|stop| stop.recorded(failed, name, what, &again))?;
    let plan = match prompt::plan(tree, answer) {
        Ok(plan) => plan,
        Err(err) => {
            let stop = Stop {
                spent: Some(Box::new(step)),
                why: format!("{err:#}"),
            };
            return Err(stop.recorded(failed, name, what, &again));
        }
    };
    let planned = Planned {
        interview: tree.id,
        plan: Some(plan),
        step: Some(step),
        note: note.map(str::to_string),
    };
    record(home, tree, tree::EV_PLANNED, &planned)
}

/// What the person does after a step of interview `name` stopped.
fn after_a_stop(name: &str) -> String {
    format!("go on with `paja project answer {name}` and the answers `{{}}`")
}

/// A step whose agent was refused or failed: what it spent, if it ran, and why it stopped.
struct Stop {
    spent: Option<Box<StepUsage>>,
    why: String,
}

impl Stop {
    /// The step's error, saying to do `again`, after `record` kept what it spent, if anything.
    fn recorded(
        self,
        record: impl Fn(Option<StepUsage>),
        name: &str,
        what: &str,
        again: &str,
    ) -> anyhow::Error {
        if let Some(spent) = self.spent {
            record(Some(*spent));
        }
        anyhow!(
            "Mestari couldn't {what} of interview {name}: {}; {again}",
            self.why
        )
    }
}

/// One session of the interview's agent, asked `prompt` and held to `schema`: refused while a
/// usage window is nearly used, as every agent is. It has no tools and no repository, so it runs
/// on the host, without credentials, in an empty scratch repository.
fn run<T: DeserializeOwned>(
    home: &Home,
    prompt: &str,
    schema: &Value,
) -> Result<(T, StepUsage), Stop> {
    let stop = |spent: Option<StepUsage>, why: String| Stop {
        spent: spent.map(Box::new),
        why,
    };
    let events = home
        .events()
        .read_all()
        .map_err(|e| stop(None, format!("{e:#}")))?;
    let models = models(&events);
    let shares = models.window_shares(&Settings::from_events(&events));
    if let Some(hold) = window_nearly_used(&events, crate::events::now_ms(), shares) {
        let resets = format_utc(hold.resets_at);
        return Err(stop(
            None,
            format!(
                "{}, so no agent started; try again after {resets}",
                hold.why
            ),
        ));
    }
    let ran = in_scratch(home, |env, base| {
        let _host = crate::sandbox::enter(None::<Arc<dyn Sandbox>>);
        let request = Request::new(env, base, &models, ROLE, prompt, Access::Prompt)
            .schema(schema)
            .without_harness();
        ClaudeCode::new(home).run(&request)?.finished()
    });
    let answer = match ran {
        Ok(answer) => answer,
        Err(err) => {
            let spent = stopped(&err).and_then(|a| a.spent.clone());
            return Err(stop(spent, format!("{err:#}")));
        }
    };
    let said = crate::mestari::problems::said(&answer, prompt::HOW);
    crate::mestari::problems::report_outside(
        home,
        home.root(),
        None,
        ROLE,
        &said,
        answer.spent.as_ref(),
    );
    let spent = answer.spent.clone().unwrap_or_default();
    match answer.output::<T>() {
        Some(Ok(output)) => Ok((output, spent)),
        Some(Err(err)) => Err(stop(
            Some(spent),
            format!("its answer has another shape ({err})"),
        )),
        None => Err(stop(Some(spent), "it gave no answer".to_string())),
    }
}

/// The models the interview chooses from: the person's latest choice for its role in any
/// repository, else [`DEFAULT_MODEL`].
fn models(events: &[crate::events::Event]) -> Models {
    let chosen = latest_choice(events, ROLE).unwrap_or(RoleModel {
        model: DEFAULT_MODEL.to_string(),
        effort: None,
    });
    Models::default().with_choices(BTreeMap::from([(ROLE.to_string(), chosen)]))
}

fn view(tree: &Tree) -> Interview {
    let (state, round) = match next(tree) {
        Next::Ask(round) => (State::Asking, Some(round)),
        Next::Planned if tree.made => (State::Made, None),
        Next::Planned => (State::Planned, None),
        _ => (State::Stopped, None),
    };
    Interview {
        name: tree.started.name.clone(),
        dir: tree.started.dir.clone(),
        state,
        spec_answers: tree.spec_answers.clone(),
        decisions: tree.settled.clone(),
        round,
        plan: tree.plan.clone(),
        cost_usd: tree.cost_usd(),
    }
}

impl Interview {
    /// The text `paja project` prints without `--json`.
    pub fn text(&self) -> String {
        let mut lines = vec![format!("project {} in {}", self.name, self.dir)];
        for d in &self.decisions {
            let by = match d.by {
                By::Person => "you",
                By::Spec => "the spec",
                By::Mestari => "Mestari",
            };
            lines.push(format!("  {}: {} (by {by})", d.title, d.answer));
        }
        if let Some(round) = &self.round {
            lines.push(format!("round {}:", round.number));
            for q in &round.questions {
                lines.push(format!("  {}. {}\n     {}", q.id, q.title, q.body));
                for (i, option) in q.options.iter().enumerate() {
                    let mark = if i == q.recommended {
                        " (recommended)"
                    } else {
                        ""
                    };
                    lines.push(format!("     {i}. {option}{mark}"));
                }
            }
            lines.push(format!(
                "answer: paja project answer {} --answers <file.json>",
                self.name
            ));
        }
        if let Some(plan) = &self.plan {
            lines.push(format!("plan: {}", plan.summary));
            lines.push(format!("  technologies: {}", plan.technologies.join(", ")));
            for (m, milestone) in (1..).zip(&plan.milestones) {
                lines.push(format!("  milestone {m}: {}", milestone.title));
                for (i, item) in (1..).zip(&milestone.items) {
                    lines.push(format!("    {m}.{i}. {}", item.title));
                }
            }
        }
        match self.state {
            State::Planned => lines.push(format!(
                "make it: paja project make {name}, or revise the plan: paja project make {name} \
                 --note \"<what to change>\"",
                name = self.name
            )),
            State::Made => lines.push(format!("made in {}", self.dir)),
            _ => {}
        }
        if self.state == State::Stopped {
            lines.push(format!(
                "a step stopped; go on with `paja project answer {}` and the answers `{{}}`",
                self.name
            ));
        }
        lines.join("\n")
    }
}
