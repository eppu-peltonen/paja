//! `paja huolto` (and `paja survey`, its `design` axis): the one agent that reads the whole
//! codebase rather than one change. Every other agent in the loop sees a diff, so code that
//! drifts from a standard one reasonable change at a time is never caught there. One run checks
//! one axis of `.paja/huolto` (`huolto/axes.rs`): it looks, compares, records and proposes
//! (`huolto/steps.rs`). The look, one fresh read-only session on the `survey` role, reads the
//! default branch against the axis's standard, given what Paja measured within its paths (the
//! structure report and the churn of recent landings, `given.rs`), and lists every problem it
//! finds. Once they are recorded, the propose step drafts at most three proposals citing them
//! (`huolto/propose.rs`), each filed as an issue titled `Huolto: <title>` with no label
//! (`huolto/issues.rs`), so it isn't work until the person adds the work label, which is their
//! approval; closing it declines it. When each axis is due is `due.rs`'s.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::agent::{start_sandbox, ClaudeCode};
use super::checks::builder_programs;
use super::huolto::axes::{self, Axis, Measure, DESIGN, HUOLTO_FILE};
use super::huolto::issues::{self, OpenSurvey};
use super::huolto::record;
use super::huolto::record::cites::Cites;
use super::huolto::run::Run;
use super::huolto::steps::{Brief, Checked, Sessions};
use super::huolto::{prompt, ROLE};
use super::vcs::fetch_tip;
use super::{is_tampered, models_on, repo_settings};
use crate::ahjo;
use crate::forge::{Forge, GhForge};
use crate::home::Home;
use crate::jono::{self, Labels};

/// A survey ran, before Huolto had axes: `{repo, base, findings, model, steps}` or `{repo, base,
/// failed: true, model, steps}`. No longer written; read as a run of the `design` axis.
pub const EV_SURVEYED: &str = "survey.ran";
pub use super::huolto::issues::{FiledProposal, Filing};
pub use super::huolto::problems::{huolto_close, huolto_status};
pub use super::huolto::propose::{Kind, Proposal, Refused};
pub use super::huolto::record::EV_HUOLTO_RAN;
pub use super::huolto::record::{
    AxisRecord, Closed, HuoltoStatus, Listed, Measured, OpenProblem, Problem, Tally,
};

mod due;
mod given;
pub use due::huolto_due;
pub(super) use due::survey_if_due;
use given::gather;

/// What one axis's run returns: at most three proposals, each with its issue, those Paja
/// refused, and the run's tally of the problems it recorded.
#[derive(Debug, Serialize)]
pub struct Survey {
    pub repo: String,
    /// The default branch's commit the run read.
    pub base: String,
    pub proposals: Vec<FiledProposal>,
    /// The proposals Paja refused to file, with why; left out when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<Refused>,
    /// What the axis's `measure command` printed; left out for an axis that counts findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<f64>,
    #[serde(flatten)]
    pub tally: Tally,
    /// Why the look found the axis's paths too big to cover, when it did; nothing was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub too_big: Option<String>,
}

/// A filed proposal as `huolto.ran` records it: its kind, title and issue, and what it cites.
#[derive(Serialize)]
struct Recorded<'a> {
    kind: Kind,
    title: &'a str,
    issue: &'a Filing,
    #[serde(flatten)]
    cites: Cites,
}

/// What `paja huolto` without an axis returns: each due axis's run, in the file's order.
#[derive(Debug, Serialize)]
pub struct Huolto {
    pub repo: String,
    pub runs: Vec<AxisRun>,
}

/// One due axis's run: `{axis, survey}` or `{axis, error}`.
#[derive(Debug, Serialize)]
pub struct AxisRun {
    pub axis: String,
    #[serde(flatten)]
    pub ran: Ran,
}

/// How a due axis's run ended.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Ran {
    Surveyed { survey: Survey },
    Failed { error: String },
}

/// `paja survey`: [`huolto`] of the `design` axis.
pub fn survey(home: &Home, repo: &Path) -> Result<Survey> {
    huolto(home, repo, DESIGN)
}

/// Check the repository checked out at `repo` along its axis `slug`: one read-only agent reads
/// its default branch and lists its problems, which Paja records, then drafts at most three
/// proposals citing them, each filed as an unlabelled `Huolto:` issue unless an open one has it.
/// Recorded as `huolto.ran` and, when it filed any, told through Posti.
pub fn huolto(home: &Home, repo: &Path, slug: &str) -> Result<Survey> {
    let repo = std::path::absolute(repo)?;
    ahjo::ensure_untampered(home, &repo)?;
    let name = jono::repo_name(home, &repo)?;
    let Some(_lock) = home.try_survey_lock(&name)? else {
        bail!("{}", already_running(&name));
    };
    survey_holding(home, &repo, name, slug)
}

/// Why a second run of Huolto on the repository `name` doesn't start.
fn already_running(name: &str) -> String {
    format!("a Huolto run of {name} is already running; wait for it to finish, then run it again")
}

/// The axis `slug` of commit `base` of `branch`: an error naming the axes there when it has no
/// such axis, and when its measure runs a program `.paja/commands` doesn't allow.
fn axis_named(repo: &Path, base: &str, branch: &str, slug: &str) -> Result<Axis> {
    let axes = axes::at(repo, base, branch)?;
    let names: Vec<String> = axes.iter().map(|a| format!("`{}`", a.slug)).collect();
    let Some(axis) = axes.into_iter().find(|a| a.slug == slug) else {
        bail!(
            "{branch} has no axis `{slug}` in {HUOLTO_FILE}; run one of {}, or declare it there",
            names.join(", ")
        );
    };
    measure_allowed(&axis, &builder_programs(repo, base)?, branch)?;
    Ok(axis)
}

/// Whether `axis`'s measure may run: an error when it runs a program not among `allowed`, the
/// programs `.paja/commands` on `branch` lets agents run.
fn measure_allowed(axis: &Axis, allowed: &[String], branch: &str) -> Result<()> {
    if let Measure::Command(command) = &axis.measure {
        if !allowed.contains(&command[0]) {
            bail!(
                "axis `{}` measures with `{}`, which the standard's commands file on {branch} \
                 (`commands` in .leima/ or .paja/) doesn't allow; add it there, or change the \
                 axis's `measure` line in {HUOLTO_FILE}",
                axis.slug,
                command[0],
            );
        }
    }
    Ok(())
}

/// [`huolto`] of `repo`, named `name`, along its axis `slug`, holding its survey lock.
fn survey_holding(home: &Home, repo: &Path, name: String, slug: &str) -> Result<Survey> {
    let settings = repo_settings(home, repo)?;
    let branch = settings.branch.as_str();
    let base = fetch_tip(repo, branch).with_context(|| {
        format!(
            "fetching origin/{branch}; check the network and that `origin` is the GitHub \
             repository"
        )
    })?;
    let axis = axis_named(repo, &base, branch, slug)?;
    let ok = ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let open = issues::open(&forge)
        .context("listing the open `Huolto:` and `Survey:` issues; check `gh auth status`")?;
    let work_label = Labels::of_default_branch(&ok)?.work;
    let given = gather(repo, &base, branch, &axis)?;
    let models = models_on(home, &name, repo, &base, branch)?;
    let run = Run {
        home,
        repo,
        name: &name,
        model: models.chosen(ROLE).map(|m| m.model.clone()),
        base,
        axis,
    };
    note_declined(&run, &forge, &open, &work_label)?;
    let (mut titles, more) = issues::open_titles(&open);
    if more > 0 {
        titles.push(format!("(and {more} older ones not shown)"));
    }
    let cited = issues::cited(&open);
    let _sandbox = crate::sandbox::enter(start_sandbox(home, repo, &run.base)?);
    let agent = ClaudeCode::new(home);
    let prompt = prompt(&run.axis, &given);
    let ran = run.in_checkout(|env| {
        // Measured first, so a broken measure spends no agent session.
        let measured = run.measure(&env.path)?;
        let sessions = Sessions {
            agent: &agent,
            env,
            models: &models,
        };
        let brief = Brief {
            prompt: &prompt,
            measured,
            cited: &cited,
            open_issues: &titles,
        };
        match run.check(&sessions, &brief) {
            // Out of the checkout as its own error, so the checkout is kept for the person.
            Err(stop) if is_tampered(&stop.error) => Err(stop.error),
            ran => Ok(ran),
        }
    });
    let checked = run.settle(ran)?;
    let (proposals, tally) = file_and_record(&run, &forge, open, &work_label, &checked)?;
    let count = |of: fn(&Filing) -> bool| proposals.iter().filter(|f| of(&f.issue)).count();
    let filed = count(|i| matches!(i, Filing::Filed { .. }));
    let failed = count(|i| matches!(i, Filing::Failed { .. }));
    if filed + failed > 0 {
        let notice = crate::posti::Notice::surveyed(&name, filed, failed, &work_label);
        crate::posti::send(home, repo, &notice);
    }
    let command = matches!(run.axis.measure, Measure::Command(_));
    Ok(Survey {
        measured: tally.measure.filter(|_| command),
        base: run.base,
        repo: name,
        proposals,
        refused: checked.refused,
        tally,
        too_big: checked.too_big,
    })
}

/// Record, as `huolto.declined`, each proposal of `run`'s axis the person declined since the
/// axis's last run: one no longer among the `open` issues, closed without the work label.
fn note_declined(
    run: &Run,
    forge: &dyn Forge,
    open: &[OpenSurvey],
    work_label: &str,
) -> Result<()> {
    let events = run.home.events().read_all()?;
    let record = record::replay(&events, run.name);
    let declined = issues::declined(forge, record.pending(&run.axis.slug), open, work_label)?;
    run.record_declined(&declined)
}

/// File the proposals `run` `checked` on `forge`, unless an `open` issue has one, each listing
/// the problems it cites as the record has them now, then record `huolto.ran` with each and
/// what it cites. The proposals with their issues, and the run's tally.
fn file_and_record(
    run: &Run,
    forge: &dyn Forge,
    open: Vec<OpenSurvey>,
    work_label: &str,
    checked: &Checked,
) -> Result<(Vec<FiledProposal>, Tally)> {
    let events = run.home.events().read_all()?;
    let record = record::replay(&events, run.name);
    let problems: Vec<Problem> = record.open(&run.axis.slug).into_iter().cloned().collect();
    let proposals = issues::Filer {
        forge,
        open,
        work_label,
        base: &run.base,
        problems: &problems,
        repo: run.repo,
        factory_home: run.home.root(),
    }
    .file(checked.proposals.clone());
    let recorded = proposals
        .iter()
        .map(|FiledProposal { proposal: p, issue }| {
            let cites = Cites {
                number: issue.filed_number(),
                problems: p.problems.clone(),
            };
            let recorded = Recorded {
                kind: p.kind,
                title: &p.title,
                issue,
                cites,
            };
            serde_json::to_value(recorded)
        })
        .collect::<serde_json::Result<Vec<_>>>()?;
    let tally = run.record_checked(checked, recorded)?;
    Ok((proposals, tally))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_measure_runs_only_a_program_commands_allows() {
        let axis = axes::parse(
            Some("axis count\npaths **\nrules CLAUDE.md\nmeasure command count --all\n"),
            "main",
        )
        .unwrap()
        .remove(0);
        let err = measure_allowed(&axis, &["cargo".into()], "main")
            .unwrap_err()
            .to_string();
        for part in [
            "`count`",
            "commands file",
            "add it there",
            "change the axis's `measure` line",
        ] {
            assert!(err.contains(part), "{part:?} not in {err}");
        }
        assert!(measure_allowed(&axis, &["count".into()], "main").is_ok());
        assert!(measure_allowed(&axis, &["cargo".into(), "count".into()], "main").is_ok());
        assert!(measure_allowed(&Axis::design(), &[], "main").is_ok());
    }

    #[test]
    fn the_surveys_checkout_has_a_name_a_person_cant_take() {
        let name = jono::env_name_for("acme/app", ROLE);
        assert!(name.ends_with("-survey"), "{name}");
        assert!(ahjo::is_paja_name(&name), "{name}");
        assert!(!ahjo::is_paja_name("survey"));
        assert!(!ahjo::is_paja_name("app-abcdeg-survey"));
    }

    #[test]
    fn a_due_runs_json_names_its_axis_and_its_survey_or_error() {
        let ran = |ran: Ran| {
            serde_json::to_value(AxisRun {
                axis: "desk".into(),
                ran,
            })
            .unwrap()
        };
        let survey = Survey {
            repo: "acme/app".into(),
            base: "abc".into(),
            proposals: Vec::new(),
            refused: Vec::new(),
            measured: None,
            tally: Tally {
                measure: Some(2.0),
                new: 1,
                seen: 1,
                gone: 0,
            },
            too_big: None,
        };
        assert_eq!(
            ran(Ran::Surveyed { survey }),
            json!({"axis": "desk", "survey": {"repo": "acme/app", "base": "abc", "proposals": [],
                   "measure": 2.0, "new": 1, "seen": 1, "gone": 0}})
        );
        assert_eq!(
            ran(Ran::Failed { error: "e".into() }),
            json!({"axis": "desk", "error": "e"})
        );
    }
}
