//! The agent steps of one axis's run, as named states: the look, a fresh read-only session that
//! lists every problem in the axis's paths; then, when the record has anything of the axis to
//! compare with, the compare, a second fresh session that hasn't seen the look's reasoning, asked
//! once more when Paja refuses its answer; then the record, where Paja writes what they decided;
//! then the propose, which resumes the session that holds the result and asks it for at most
//! three proposals citing the recorded problems, each held to `propose.rs`'s rules. Paja files
//! the proposals and records the run (`run.rs`, `survey.rs`).

use std::collections::HashSet;

use anyhow::{anyhow, Result};

use super::compare::{self, Comparing};
use super::propose::{self, Proposal, Proposed, Proposing, Refused};
use super::record::{self, At, Compared, Decided, Listed, Looked, Record};
use super::run::Run;
use super::{problems, schema, Surveyed, ROLE};
use crate::ahjo::Env;
use crate::mestari::problems as reports;
use crate::mestari::session::{stopped, Access, Agent, Answer, Request, Start};
use crate::mestari::{is_tampered, Models, StepUsage};

/// What a run's sessions run on.
pub(in crate::mestari) struct Sessions<'a> {
    pub(in crate::mestari) agent: &'a dyn Agent,
    pub(in crate::mestari) env: &'a Env,
    pub(in crate::mestari) models: &'a Models,
}

/// What a run's steps are given: the look's prompt, what the axis's `measure command` printed,
/// if it has one, and the open Huolto issues, by the ids they cite and their titles.
pub(in crate::mestari) struct Brief<'a> {
    pub(in crate::mestari) prompt: &'a str,
    pub(in crate::mestari) measured: Option<f64>,
    pub(in crate::mestari) cited: &'a HashSet<String>,
    pub(in crate::mestari) open_issues: &'a [String],
}

/// What a run's agent steps found, decided and proposed, for Paja to file and record.
pub(in crate::mestari) struct Checked {
    /// The proposals Paja took, to file.
    pub(in crate::mestari) proposals: Vec<Proposal>,
    /// The proposals Paja refused, with why.
    pub(in crate::mestari) refused: Vec<Refused>,
    /// What was decided about each problem; None when the axis was too big to look at.
    pub(in crate::mestari) decided: Option<Decided>,
    /// Why the look found the axis too big to cover.
    pub(in crate::mestari) too_big: Option<String>,
    /// The axis's measure for the run.
    pub(in crate::mestari) measure: Option<f64>,
    /// What each session spent, in order.
    pub(in crate::mestari) spent: Vec<StepUsage>,
}

/// A run's steps that stopped short: what they spent, and why.
pub(in crate::mestari) struct Unchecked {
    spent: Vec<StepUsage>,
    pub(in crate::mestari) error: anyhow::Error,
}

/// Where a run's agent steps are.
enum Step {
    /// The look session.
    Look,
    /// The compare session.
    Compare(Comparison),
    /// Paja writes what was decided.
    Record(Settled),
    /// The propose session.
    Propose(Settled),
    /// Nothing more to ask.
    Done {
        settled: Settled,
        proposals: Vec<Proposal>,
        refused: Vec<Refused>,
    },
}

/// What the compare session is to settle: the look's `listed` against the record, and why its
/// first answer was refused, on its one retry.
struct Comparison {
    listed: Vec<Listed>,
    refused: Option<String>,
}

/// What the look and the compare settled, and the session that holds it, to resume.
struct Settled {
    looked: Looked,
    decided: Option<Decided>,
    holder: Holder,
}

/// A session that holds a run's result: the role it ran as, and its id when the agent gave one.
struct Holder {
    role: &'static str,
    id: Option<String>,
}

impl Run<'_> {
    /// Record what the session of `step` reported with its environment, outside any item.
    fn report(&self, answer: &Answer, step: &str) {
        let said = reports::said(answer, super::HOW);
        let spent = answer.spent.as_ref();
        reports::report_outside(self.home, self.repo, Some(self.name), step, &said, spent);
    }
}

/// Run `request`'s session to its end, adding what it spent to `spent`, a stopped one's too.
fn ask(agent: &dyn Agent, request: &Request, spent: &mut Vec<StepUsage>) -> Result<Answer> {
    match agent.run(request)?.finished() {
        Ok(answer) => {
            spent.push(answer.spent.clone().unwrap_or_default());
            Ok(answer)
        }
        Err(err) => {
            if let Some(used) = stopped(&err).and_then(|a| a.spent.clone()) {
                spent.push(used);
            }
            Err(err)
        }
    }
}

/// The axis's measure: what its `measure command` printed, else the count of problems the look
/// listed; none when it was too big to look at and counts findings.
fn measure(looked: &Looked, measured: Option<f64>) -> Option<f64> {
    match looked {
        Looked::TooBig { .. } => measured,
        Looked::Listed(listed) => measured.or(Some(listed.len() as f64)),
    }
}

impl Run<'_> {
    /// Look, compare when the record has anything to compare with, record, then propose.
    pub(in crate::mestari) fn check(
        &self,
        sessions: &Sessions,
        brief: &Brief,
    ) -> Result<Checked, Unchecked> {
        let mut spent = Vec::new();
        let mut step = Step::Look;
        loop {
            let next = match step {
                Step::Look => self.look(sessions, brief.prompt, &mut spent),
                Step::Compare(comparison) => self.compare(sessions, comparison, &mut spent),
                Step::Record(settled) => self.write(settled),
                Step::Propose(settled) => self.propose(sessions, brief, settled, &mut spent),
                Step::Done {
                    settled,
                    proposals,
                    refused,
                } => {
                    let too_big = match &settled.looked {
                        Looked::TooBig { why } => Some(why.clone()),
                        Looked::Listed(_) => None,
                    };
                    return Ok(Checked {
                        measure: measure(&settled.looked, brief.measured),
                        proposals,
                        refused,
                        decided: settled.decided,
                        too_big,
                        spent,
                    });
                }
            };
            step = next.map_err(|error| Unchecked {
                spent: std::mem::take(&mut spent),
                error,
            })?;
        }
    }

    /// The run's outcome once its checkout is done: what it found, or its error, recorded as a
    /// failed run with what it spent unless it stops Paja.
    pub(in crate::mestari) fn settle(
        &self,
        ran: Result<Result<Checked, Unchecked>>,
    ) -> Result<Checked> {
        let ran = ran.unwrap_or_else(|error| {
            Err(Unchecked {
                spent: Vec::new(),
                error,
            })
        });
        match ran {
            Ok(checked) => Ok(checked),
            Err(Unchecked { error, .. }) if is_tampered(&error) => Err(error),
            Err(Unchecked { spent, error }) => Err(self.failed(&spent, format!("{error:#}"))),
        }
    }

    /// The record of the run's repository, as the log holds it now.
    fn replayed(&self) -> Result<Record> {
        Ok(record::replay(&self.home.events().read_all()?, self.name))
    }

    /// The look: its list; then the compare, unless it found the axis too big or the record has
    /// nothing of the axis to compare with, when every problem is new.
    fn look(&self, sessions: &Sessions, prompt: &str, spent: &mut Vec<StepUsage>) -> Result<Step> {
        let record = self.replayed()?;
        let schema = schema();
        let request = Request::new(
            sessions.env,
            &self.base,
            sessions.models,
            ROLE,
            prompt,
            Access::Read,
        )
        .schema(&schema);
        let answer = ask(sessions.agent, &request, spent)?;
        self.report(&answer, request.step);
        let Some(Ok(Surveyed { problems })) = answer.output::<Surveyed>() else {
            return Err(anyhow!("the agent gave no list of problems"));
        };
        let slug = self.axis.slug.as_str();
        let known = !record.open(slug).is_empty() || !record.closed(slug).is_empty();
        let holder = Holder {
            role: ROLE,
            id: answer.session_id.clone(),
        };
        Ok(match Looked::of(problems) {
            Looked::Listed(listed) if known => Step::Compare(Comparison {
                listed,
                refused: None,
            }),
            Looked::Listed(listed) => Step::Record(Settled {
                decided: Some(Decided::all_new(listed.clone())),
                looked: Looked::Listed(listed),
                holder,
            }),
            looked => Step::Record(Settled {
                looked,
                decided: None,
                holder,
            }),
        })
    }

    /// The compare: done when Paja takes its answer, asked once more when it refuses the first,
    /// and an error when it refuses the second. It is told which open problems a landed change
    /// should have fixed.
    fn compare(
        &self,
        sessions: &Sessions,
        comparison: Comparison,
        spent: &mut Vec<StepUsage>,
    ) -> Result<Step> {
        let Comparison { listed, refused } = comparison;
        let record = self.replayed()?;
        let slug = self.axis.slug.as_str();
        let (open, closed, fixed) = (record.open(slug), record.closed(slug), record.fixed(slug));
        let prompt = compare::prompt(&Comparing {
            axis: &self.axis,
            listed: &listed,
            open: &open,
            closed: &closed,
            fixed: &fixed,
            refused: refused.as_deref(),
        });
        let schema = compare::schema();
        let request = Request::new(
            sessions.env,
            &self.base,
            sessions.models,
            compare::ROLE,
            &prompt,
            Access::Read,
        )
        .schema(&schema);
        let answer = ask(sessions.agent, &request, spent)?;
        self.report(&answer, request.step);
        let decided = match answer.output::<Compared>() {
            None => Err("it gave no answer".to_string()),
            Some(Err(err)) => Err(format!("its answer has another shape: {err}")),
            Some(Ok(compared)) => record::decide(&record, slug, &listed, &compared),
        };
        match (decided, refused) {
            (Ok(decided), _) => Ok(Step::Record(Settled {
                looked: Looked::Listed(listed),
                decided: Some(decided),
                holder: Holder {
                    role: compare::ROLE,
                    id: answer.session_id.clone(),
                },
            })),
            (Err(why), None) => Ok(Step::Compare(Comparison {
                listed,
                refused: Some(why),
            })),
            (Err(why), Some(_)) => Err(anyhow!(
                "Paja refused the compare step's answer twice, the second time because {why}"
            )),
        }
    }

    /// The record: what was decided about each problem, written to the log; then the propose,
    /// unless the axis was too big to look at.
    fn write(&self, settled: Settled) -> Result<Step> {
        let Some(decided) = &settled.decided else {
            return Ok(Step::Done {
                settled,
                proposals: Vec::new(),
                refused: Vec::new(),
            });
        };
        let at = At {
            repo: self.name,
            axis: &self.axis.slug,
            base: &self.base,
        };
        problems::write(self.home, self.repo, &at, decided)?;
        Ok(Step::Propose(settled))
    }

    /// The propose: the session that holds the result, resumed and asked for proposals citing
    /// the open problems no open issue cites and no declined proposal did; none asked when there
    /// are none such.
    fn propose(
        &self,
        sessions: &Sessions,
        brief: &Brief,
        settled: Settled,
        spent: &mut Vec<StepUsage>,
    ) -> Result<Step> {
        let record = self.replayed()?;
        let slug = self.axis.slug.as_str();
        let proposable = record.proposable(slug, brief.cited);
        if proposable.is_empty() {
            return Ok(Step::Done {
                settled,
                proposals: Vec::new(),
                refused: Vec::new(),
            });
        }
        let prompt = propose::prompt(&Proposing {
            axis: &self.axis,
            proposable: &proposable,
            open_issues: brief.open_issues,
            measure: measure(&settled.looked, brief.measured),
        });
        let schema = propose::schema();
        let start = match &settled.holder.id {
            Some(id) => Start::Resume(id),
            None => Start::Fresh,
        };
        let request = Request::new(
            sessions.env,
            &self.base,
            sessions.models,
            settled.holder.role,
            &prompt,
            Access::Read,
        )
        .step(propose::STEP, None)
        .schema(&schema)
        .start(start);
        let answer = ask(sessions.agent, &request, spent)?;
        self.report(&answer, request.step);
        let Some(Ok(Proposed { proposals })) = answer.output::<Proposed>() else {
            return Err(anyhow!("the propose step gave no list of proposals"));
        };
        let (proposals, refused) = propose::validate(proposals, slug, &proposable);
        Ok(Step::Done {
            settled,
            proposals,
            refused,
        })
    }
}

#[cfg(test)]
mod tests;
