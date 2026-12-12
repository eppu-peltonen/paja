//! The interview as the event log has it: the `interview.*` events' payloads, the tree they
//! replay into, and the pure rule [`next`] that decides the interview's next step from it. No
//! process, file or clock: the caller reads the log and runs the step.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::plan::{ItemRef, Plan};
use crate::events::Event;
use crate::run::StepUsage;

/// An interview started: a [`Started`].
pub const EV_STARTED: &str = "interview.started";
/// Mestari proposed the next round's questions, or its agent failed and only spent: an [`Asked`].
pub const EV_ASKED: &str = "interview.asked";
/// Questions were settled, by the person or with Mestari's recommendations: an [`Answered`].
pub const EV_ANSWERED: &str = "interview.answered";
/// Mestari wrote the plan, or revised it after the person's note, or its agent failed and only
/// spent: a [`Planned`].
pub const EV_PLANNED: &str = "interview.planned";
/// The planned project was made: a [`Made`].
pub const EV_MADE: &str = "interview.made";
/// One of the plan's items was filed on the repository the made project was connected to: a
/// [`Filed`].
pub const EV_FILED: &str = "interview.filed";
/// The work issue that brings the made project's `docs/plan.md` up to date with a milestone's
/// numbers was filed, milestone 1's by `paja init --connect`, each later one's by a run: a
/// [`PlanFiled`].
pub const EV_PLAN_FILED: &str = "interview.plan_filed";
/// The made project was connected to its GitHub repository and every one of the plan's issues
/// was filed there: a [`Connected`].
pub const EV_CONNECTED: &str = "interview.connected";

/// The most questions one round asks.
pub const ROUND_QUESTIONS: usize = 6;
/// The rounds the person answers before the rest take Mestari's recommendations.
pub const MAX_ROUNDS: u32 = 8;
/// The most stacks a plan names, and so the most parts the person is asked a preference for over
/// the whole interview.
pub const MAX_STACKS: usize = 4;

/// One question Mestari asks: about the product, the intent, or a preference for a part.
/// `recommended` is the index of the option Mestari recommends, counted from 0; `requires` the ids
/// of the questions that must be settled before it is asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub title: String,
    pub body: String,
    pub options: Vec<String>,
    pub recommended: usize,
    pub kind: Kind,
    #[serde(default)]
    pub requires: Vec<String>,
}

/// What a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// What the product does: its features, its screens, its data.
    Product,
    /// Why and for whom: its users, its scope, what matters most.
    Intent,
    /// Whether the person prefers a technology for one of the plan's few parts (its language,
    /// framework or engine, data store, where it runs), with Mestari's own choice as the
    /// recommendation. At most [`MAX_STACKS`] are kept over the whole interview; sub-systems and
    /// libraries are Mestari's to choose in the plan.
    Preference,
}

/// A question the person's spec file already answers, with the words it answers it in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecAnswer {
    pub id: String,
    pub title: String,
    pub answer: String,
    pub quote: String,
}

/// Who settled a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    Person,
    Spec,
    Mestari,
}

/// A settled decision: the question's id (none for a technical choice in the plan), what was
/// decided, who decided it and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    pub answer: String,
    pub by: By,
    pub why: String,
}

/// The person's spec file, as it was read when the interview started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub file: String,
    pub text: String,
}

/// `interview.started`: the new project's name and folder, and what the person gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub name: String,
    pub dir: String,
    pub about: Option<String>,
    pub spec: Option<Spec>,
    pub prefer: Vec<String>,
}

/// What one round's agent proposed: every question still worth asking, and the questions the
/// spec answers that weren't listed before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub questions: Vec<Question>,
    pub spec_answers: Vec<SpecAnswer>,
}

/// `interview.asked`: the proposal of interview `interview` (its `interview.started` event's
/// sequence number), or none when the agent failed and the event records only what it spent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    pub interview: u64,
    pub proposal: Option<Proposal>,
    pub step: Option<StepUsage>,
}

/// `interview.answered`: what round `round` settled. `rest` says the open questions take
/// Mestari's recommendations from now on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answered {
    pub interview: u64,
    pub round: u32,
    pub settled: Vec<Decision>,
    pub rest: bool,
}

/// `interview.planned`: the plan, or none when the agent failed and the event records only what
/// it spent. `note` is the person's note a revised plan follows. `again` is what the second
/// session spent when the first answer left parts of the spec without a place and was sent back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub interview: u64,
    pub plan: Option<Plan>,
    pub step: Option<StepUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<StepUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `interview.made`: the project the plan of interview `interview` describes was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub interview: u64,
}

/// `interview.filed`: the plan's item `issue` (from 1) of milestone `milestone` (from 1) was filed
/// as issue `number`, at `url`. An event from before milestones has no `milestone`: its `issue`
/// is a place in the flat list a plan then had, which replays as milestone 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filed {
    pub interview: u64,
    #[serde(default = "first_milestone")]
    pub milestone: usize,
    pub issue: usize,
    pub number: u64,
    pub url: String,
}

fn first_milestone() -> usize {
    1
}

impl Filed {
    /// The plan's item this filed.
    pub fn item(&self) -> ItemRef {
        ItemRef {
            milestone: self.milestone,
            item: self.issue,
        }
    }
}

/// `interview.plan_filed`: the work issue that records milestone `milestone`'s issue numbers in
/// the made project's `docs/plan.md` was filed as issue `number`, at `url`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanFiled {
    pub interview: u64,
    pub milestone: usize,
    pub number: u64,
    pub url: String,
}

/// `interview.connected`: the project interview `interview` made is connected to `repo`
/// (`owner/name`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connected {
    pub interview: u64,
    pub repo: String,
}

/// One interview, replayed from its events.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    /// The sequence number of its `interview.started` event, which its other events name.
    pub id: u64,
    pub started: Started,
    /// The settled decisions in the order they were settled; a later one for the same id
    /// replaces the earlier.
    pub settled: Vec<Decision>,
    pub spec_answers: Vec<SpecAnswer>,
    /// The questions of the latest proposal.
    pub proposed: Vec<Question>,
    /// The ids of the `preference` questions settled so far, which count towards [`MAX_STACKS`].
    preferences: BTreeSet<String>,
    /// Whether the latest proposal came after the latest answers.
    pub proposed_since_answered: bool,
    /// The rounds answered so far.
    pub rounds: u32,
    pub rest: bool,
    pub plan: Option<Plan>,
    /// The person's notes on the plan, in the order its revisions followed them.
    pub notes: Vec<String>,
    /// Whether the planned project was made.
    pub made: bool,
    /// The plan's items filed so far, by their place in the plan.
    pub filed: BTreeMap<ItemRef, Filed>,
    /// The issues that bring `docs/plan.md` up to date with each milestone's numbers once it is
    /// filed, milestone 1's by `paja init --connect`, by that milestone.
    pub plan_filed: BTreeMap<usize, PlanFiled>,
    /// The GitHub repository the made project was connected to, once it was.
    pub connected: Option<String>,
    /// What the interview's agents spent.
    pub spent: Vec<StepUsage>,
    /// The sequence number of its latest event, so a step can tell whether another went on.
    pub last_seq: u64,
}

/// A round the person answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Round {
    pub number: u32,
    pub questions: Vec<Question>,
}

/// The interview's next step.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// The person answers this round.
    Ask(Round),
    /// Mestari's agent proposes the questions of round `.0`.
    Propose(u32),
    /// The open questions take Mestari's recommendations.
    SettleRest,
    /// Everything is settled: Mestari's agent writes the plan.
    WritePlan,
    /// The plan is written.
    Planned,
}

impl Tree {
    /// The interview `started`, recorded as event `id`, before anything else happened.
    pub fn new(id: u64, started: Started) -> Self {
        Tree {
            id,
            started,
            settled: Vec::new(),
            spec_answers: Vec::new(),
            proposed: Vec::new(),
            preferences: BTreeSet::new(),
            proposed_since_answered: false,
            rounds: 0,
            rest: false,
            plan: None,
            notes: Vec::new(),
            made: false,
            filed: BTreeMap::new(),
            plan_filed: BTreeMap::new(),
            connected: None,
            spent: Vec::new(),
            last_seq: id,
        }
    }

    /// The interview `name` in `events`: the latest one started under that name, replayed.
    pub fn named(events: &[Event], name: &str) -> Option<Self> {
        Self::latest(events, |s| s.name == name)
    }

    /// The latest interview in `events` started for a folder `dir` says is the one, replayed.
    pub fn in_dir(events: &[Event], dir: impl Fn(&str) -> bool) -> Option<Self> {
        Self::latest(events, |s| dir(&s.dir))
    }

    /// Every interview started in `events`, in the order they were started, each replayed, in one
    /// pass over the log.
    pub fn all(events: &[Event]) -> Vec<Self> {
        let mut trees: Vec<Tree> = Vec::new();
        let mut at: BTreeMap<u64, usize> = BTreeMap::new();
        for event in events {
            if event.kind == EV_STARTED {
                if let Ok(started) = serde_json::from_value::<Started>(event.data.clone()) {
                    at.insert(event.seq, trees.len());
                    trees.push(Tree::new(event.seq, started));
                }
            } else if let Some(&i) = event.data["interview"].as_u64().and_then(|id| at.get(&id)) {
                trees[i].apply(event);
            }
        }
        trees
    }

    /// The latest interview started in `events`, whatever its name, replayed.
    pub fn newest(events: &[Event]) -> Option<Self> {
        Self::latest(events, |_| true)
    }

    /// The latest interview in `events` whose start `wanted`, replayed.
    fn latest(events: &[Event], wanted: impl Fn(&Started) -> bool) -> Option<Self> {
        let (id, started) = events
            .iter()
            .rev()
            .filter(|e| e.kind == EV_STARTED)
            .filter_map(|e| {
                Some((
                    e.seq,
                    serde_json::from_value::<Started>(e.data.clone()).ok()?,
                ))
            })
            .find(|(_, s)| wanted(s))?;
        let mut tree = Tree::new(id, started);
        for event in events.iter().filter(|e| e.seq > id) {
            tree.apply(event);
        }
        Some(tree)
    }

    /// The name of an interview started for folder `dir` in `events`, if one was.
    pub fn name_for_dir(events: &[Event], dir: &str) -> Option<String> {
        events
            .iter()
            .filter(|e| e.kind == EV_STARTED)
            .filter_map(|e| serde_json::from_value::<Started>(e.data.clone()).ok())
            .find(|s| s.dir == dir)
            .map(|s| s.name)
    }

    /// The tree after `event`; an event of another interview, or one Paja can't read, changes
    /// nothing.
    pub fn apply(&mut self, event: &Event) {
        let ours = event.data["interview"].as_u64() == Some(self.id);
        if !ours {
            return;
        }
        let data = event.data.clone();
        match event.kind.as_str() {
            EV_ASKED => {
                let Ok(asked) = serde_json::from_value::<Asked>(data) else {
                    return;
                };
                self.spent.extend(asked.step);
                if let Some(proposal) = asked.proposal {
                    self.propose(proposal);
                }
            }
            EV_ANSWERED => {
                let Ok(answered) = serde_json::from_value::<Answered>(data) else {
                    return;
                };
                for decision in answered.settled {
                    let preference = self.proposed.iter().find(|q| {
                        q.kind == Kind::Preference && Some(&q.id) == decision.id.as_ref()
                    });
                    if let Some(q) = preference {
                        self.preferences.insert(q.id.clone());
                    }
                    self.settle(decision);
                }
                self.rounds = self.rounds.max(answered.round);
                self.rest |= answered.rest;
                self.proposed_since_answered = false;
            }
            EV_PLANNED => {
                let Ok(planned) = serde_json::from_value::<Planned>(data) else {
                    return;
                };
                self.spent.extend(planned.step);
                self.spent.extend(planned.again);
                if let Some(mut plan) = planned.plan {
                    if plan.technologies.is_empty() {
                        plan.technologies = plan.stacks.clone();
                    }
                    self.plan = Some(plan);
                    self.notes.extend(planned.note);
                }
            }
            EV_MADE => self.made = true,
            EV_FILED => {
                let Ok(filed) = serde_json::from_value::<Filed>(data) else {
                    return;
                };
                self.filed.entry(filed.item()).or_insert(filed);
            }
            EV_PLAN_FILED => {
                let Ok(filed) = serde_json::from_value::<PlanFiled>(data) else {
                    return;
                };
                self.plan_filed.entry(filed.milestone).or_insert(filed);
            }
            EV_CONNECTED => {
                let Ok(connected) = serde_json::from_value::<Connected>(data) else {
                    return;
                };
                self.connected = Some(connected.repo);
            }
            _ => return,
        }
        self.last_seq = event.seq;
    }

    fn propose(&mut self, proposal: Proposal) {
        for answer in proposal.spec_answers {
            if !self.spec_answers.iter().any(|a| a.id == answer.id) {
                self.settle(Decision {
                    id: Some(answer.id.clone()),
                    title: answer.title.clone(),
                    answer: answer.answer.clone(),
                    by: By::Spec,
                    why: format!("The spec says: \"{}\"", answer.quote),
                });
                self.spec_answers.push(answer);
            }
        }
        self.proposed = self.within_preference_budget(proposal.questions);
        self.proposed_since_answered = true;
    }

    /// `questions` with the `preference` questions past [`MAX_STACKS`] over the interview
    /// dropped, in the order proposed: those settled count, and Mestari decides the rest in the
    /// plan. Product and intent questions, and a question already settled (by the person, the
    /// spec or Mestari), all stay without taking a place; [`Tree::open`] never asks the settled.
    fn within_preference_budget(&self, questions: Vec<Question>) -> Vec<Question> {
        let mut left = MAX_STACKS.saturating_sub(self.preferences.len());
        let settled = self.settled_ids();
        questions
            .into_iter()
            .filter(|q| {
                if q.kind != Kind::Preference || settled.contains(q.id.as_str()) {
                    return true;
                }
                let keep = left > 0;
                left = left.saturating_sub(1);
                keep
            })
            .collect()
    }

    fn settle(&mut self, decision: Decision) {
        self.settled
            .retain(|d| d.id.is_none() || d.id != decision.id);
        self.settled.push(decision);
    }

    /// The ids of the settled decisions.
    pub fn settled_ids(&self) -> BTreeSet<&str> {
        self.settled
            .iter()
            .filter_map(|d| d.id.as_deref())
            .collect()
    }

    /// The proposed questions not settled yet.
    pub fn open(&self) -> Vec<&Question> {
        let settled = self.settled_ids();
        self.proposed
            .iter()
            .filter(|q| !settled.contains(q.id.as_str()))
            .collect()
    }

    /// What the interview's agents spent, when every step said.
    pub fn cost_usd(&self) -> Option<f64> {
        self.spent.iter().map(|s| s.cost_usd).sum()
    }
}

/// The interview's next step: the plan once written; with the rest left to Mestari or after
/// [`MAX_ROUNDS`] rounds, the open questions settled by recommendation and then the plan; a new
/// proposal after each round's answers; else the next round, at most [`ROUND_QUESTIONS`] open
/// questions whose prerequisites are settled, in the order proposed. Open questions whose
/// prerequisites can never be settled take Mestari's recommendations, and with nothing open the
/// plan is written.
pub fn next(tree: &Tree) -> Next {
    if tree.plan.is_some() {
        return Next::Planned;
    }
    let open = tree.open();
    if tree.rest || tree.rounds >= MAX_ROUNDS {
        return if open.is_empty() {
            Next::WritePlan
        } else {
            Next::SettleRest
        };
    }
    if !tree.proposed_since_answered {
        return Next::Propose(tree.rounds + 1);
    }
    let settled = tree.settled_ids();
    let questions: Vec<Question> = open
        .iter()
        .filter(|q| q.requires.iter().all(|r| settled.contains(r.as_str())))
        .take(ROUND_QUESTIONS)
        .map(|q| (*q).clone())
        .collect();
    if !questions.is_empty() {
        return Next::Ask(Round {
            number: tree.rounds + 1,
            questions,
        });
    }
    if open.is_empty() {
        Next::WritePlan
    } else {
        Next::SettleRest
    }
}

/// The round Mestari's settling of the open questions is recorded as: the rounds so far when the
/// rest was left to Mestari or the cap is reached, else the next round, so settling questions
/// held back for a prerequisite counts towards [`MAX_ROUNDS`].
pub fn settle_rest_round(tree: &Tree) -> u32 {
    if tree.rest || tree.rounds >= MAX_ROUNDS {
        tree.rounds
    } else {
        tree.rounds + 1
    }
}

/// The open questions of `tree` settled with Mestari's recommendations.
pub fn recommendations(tree: &Tree) -> Vec<Decision> {
    let why = if tree.rest {
        "Mestari's recommendation, taken for the rest.".to_string()
    } else if tree.rounds >= MAX_ROUNDS {
        format!("Mestari's recommendation, taken after round {MAX_ROUNDS}.")
    } else {
        "Mestari's recommendation: what it rests on was never asked.".to_string()
    };
    tree.open()
        .into_iter()
        .map(|q| Decision {
            id: Some(q.id.clone()),
            title: q.title.clone(),
            answer: q.options.get(q.recommended).cloned().unwrap_or_default(),
            by: By::Mestari,
            why: why.clone(),
        })
        .collect()
}
