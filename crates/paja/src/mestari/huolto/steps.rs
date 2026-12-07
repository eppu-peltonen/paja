//! The agent steps of one axis's run, as named states: the look, a fresh read-only session that
//! lists every problem in the axis's paths and drafts the specs; then, when the record has
//! anything of the axis to compare with, the compare, a second fresh session that hasn't seen
//! the look's reasoning, asked once more when Paja refuses its answer. Paja records what they
//! decided (`run.rs`, `problems.rs`).

use anyhow::{anyhow, Result};

use super::compare::{self, Comparing};
use super::record::{self, Compared, Decided, Listed, Looked, Record};
use super::run::Run;
use super::{findings, schema, SurveyFinding, Surveyed, ROLE};
use crate::ahjo::Env;
use crate::mestari::session::{stopped, Access, Agent, Answer, Request};
use crate::mestari::{is_tampered, Models, StepUsage};

/// What a run's sessions run on.
pub(in crate::mestari) struct Sessions<'a> {
    pub(in crate::mestari) agent: &'a dyn Agent,
    pub(in crate::mestari) env: &'a Env,
    pub(in crate::mestari) models: &'a Models,
}

/// What a run's agent steps found and decided, for Paja to record.
pub(in crate::mestari) struct Checked {
    pub(in crate::mestari) findings: Vec<SurveyFinding>,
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
    /// Nothing more to ask.
    Done {
        findings: Vec<SurveyFinding>,
        looked: Looked,
        decided: Option<Decided>,
    },
}

/// What the compare session is to settle: the look's `listed` against the record, its specs
/// kept for after, and why its first answer was refused, on its one retry.
struct Comparison {
    findings: Vec<SurveyFinding>,
    listed: Vec<Listed>,
    refused: Option<String>,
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

impl Run<'_> {
    /// Look, then compare when the record has anything to compare with, given the look's
    /// `prompt` and what the axis's `measure command` printed, if it has one.
    pub(in crate::mestari) fn look_and_compare(
        &self,
        sessions: &Sessions,
        prompt: &str,
        measured: Option<f64>,
    ) -> Result<Checked, Unchecked> {
        let mut spent = Vec::new();
        let record = match self.home.events().read_all() {
            Ok(events) => record::replay(&events, self.name),
            Err(error) => return Err(Unchecked { spent, error }),
        };
        let mut step = Step::Look;
        loop {
            let next = match step {
                Step::Look => self.look(sessions, prompt, &record, &mut spent),
                Step::Compare(comparison) => {
                    self.compare(sessions, &record, comparison, &mut spent)
                }
                Step::Done {
                    findings,
                    looked,
                    decided,
                } => {
                    let (measure, too_big) = match looked {
                        Looked::TooBig { why } => (measured, Some(why)),
                        Looked::Listed(listed) => (measured.or(Some(listed.len() as f64)), None),
                    };
                    return Ok(Checked {
                        findings,
                        decided,
                        too_big,
                        measure,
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

    /// The look: its specs and its list; then the compare, unless it found the axis too big or
    /// the record has nothing of the axis to compare with, when every problem is new.
    fn look(
        &self,
        sessions: &Sessions,
        prompt: &str,
        record: &Record,
        spent: &mut Vec<StepUsage>,
    ) -> Result<Step> {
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
        let Some(Ok(Surveyed {
            findings: specs,
            problems,
        })) = answer.output::<Surveyed>()
        else {
            return Err(anyhow!("the agent gave no list of problems and findings"));
        };
        let findings = findings(specs);
        let slug = self.axis.slug.as_str();
        let known = !record.open(slug).is_empty() || !record.closed(slug).is_empty();
        Ok(match Looked::of(problems) {
            Looked::Listed(listed) if known => Step::Compare(Comparison {
                findings,
                listed,
                refused: None,
            }),
            Looked::Listed(listed) => Step::Done {
                findings,
                decided: Some(Decided::all_new(listed.clone())),
                looked: Looked::Listed(listed),
            },
            looked => Step::Done {
                findings,
                looked,
                decided: None,
            },
        })
    }

    /// The compare: done when Paja takes its answer, asked once more when it refuses the first,
    /// and an error when it refuses the second.
    fn compare(
        &self,
        sessions: &Sessions,
        record: &Record,
        comparison: Comparison,
        spent: &mut Vec<StepUsage>,
    ) -> Result<Step> {
        let Comparison {
            findings,
            listed,
            refused,
        } = comparison;
        let slug = self.axis.slug.as_str();
        let (open, closed) = (record.open(slug), record.closed(slug));
        let prompt = compare::prompt(&Comparing {
            axis: &self.axis,
            listed: &listed,
            open: &open,
            closed: &closed,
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
        let decided = match answer.output::<Compared>() {
            None => Err("it gave no answer".to_string()),
            Some(Err(err)) => Err(format!("its answer has another shape: {err}")),
            Some(Ok(compared)) => record::decide(record, slug, &listed, &compared),
        };
        match (decided, refused) {
            (Ok(decided), _) => Ok(Step::Done {
                findings,
                looked: Looked::Listed(listed),
                decided: Some(decided),
            }),
            (Err(why), None) => Ok(Step::Compare(Comparison {
                findings,
                listed,
                refused: Some(why),
            })),
            (Err(why), Some(_)) => Err(anyhow!(
                "Paja refused the compare step's answer twice, the second time because {why}"
            )),
        }
    }
}

#[cfg(test)]
mod tests;
