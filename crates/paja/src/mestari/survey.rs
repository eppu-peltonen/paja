//! `paja huolto` (and `paja survey`, its `design` axis): the one agent that reads the whole
//! codebase rather than one change. Every other agent in the loop sees a diff, so code that
//! drifts from a standard one reasonable change at a time is never caught there. One run checks
//! one axis of `.paja/huolto` (`huolto/axes.rs`): it looks, compares and records
//! (`huolto/steps.rs`). The look, one fresh read-only session on the `survey` role, reads the
//! default branch against the axis's standard, given what Paja measured within its paths (the
//! structure report and the churn of recent landings, `given.rs`), lists every problem it finds
//! and drafts at most three specs, worst first. Each spec is filed as an issue titled `Huolto:
//! <title>` with no label (`huolto/issues.rs`), so it isn't work until the person adds the work label,
//! which is their approval. When each axis is due is `due.rs`'s.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use super::agent::{start_sandbox, ClaudeCode};
use super::checks::builder_programs;
use super::huolto::axes::{self, Axis, Measure, DESIGN, HUOLTO_FILE};
use super::huolto::record::Tally;
use super::huolto::run::Run;
use super::huolto::steps::Sessions;
use super::huolto::{prompt, ROLE};
use super::vcs::fetch_tip;
use super::{is_tampered, models_on, repo_settings};
use crate::ahjo;
use crate::forge::GhForge;
use crate::home::Home;
use crate::jono::{self, Labels};

/// A survey ran, before Huolto had axes: `{repo, base, findings, model, steps}` or `{repo, base,
/// failed: true, model, steps}`. No longer written; read as a run of the `design` axis.
pub const EV_SURVEYED: &str = "survey.ran";
pub use super::huolto::problems::{huolto_close, huolto_status};
pub use super::huolto::record::EV_HUOLTO_RAN;
pub use super::huolto::SurveyFinding;

mod due;
mod given;
use super::huolto::issues;
pub use super::huolto::issues::{FiledFinding, Filing};
pub use due::huolto_due;
pub(super) use due::survey_if_due;
use given::gather;

/// What one axis's run returns: at most three findings, worst first, each with its issue, and
/// the run's tally of the problems it recorded.
#[derive(Debug, Serialize)]
pub struct Survey {
    pub repo: String,
    /// The default branch's commit the run read.
    pub base: String,
    pub findings: Vec<FiledFinding>,
    /// What the axis's `measure command` printed; left out for an axis that counts findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<f64>,
    #[serde(flatten)]
    pub tally: Tally,
    /// Why the look found the axis's paths too big to cover, when it did; nothing was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub too_big: Option<String>,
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
/// its default branch and drafts at most three specs, each filed as an unlabelled `Huolto:`
/// issue unless an open one has it. Recorded as `huolto.ran` and, when it filed any, told
/// through Posti.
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
                "axis `{}` measures with `{}`, which {} on {branch} doesn't allow; add it \
                 there, or change the axis's `measure` line in {HUOLTO_FILE}",
                axis.slug,
                command[0],
                crate::hook::COMMANDS_FILE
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
    let (mut titles, more) = issues::open_titles(&open);
    if more > 0 {
        titles.push(format!("(and {more} older ones not shown)"));
    }
    let given = gather(repo, &base, branch, &axis, titles)?;
    let models = models_on(home, &name, repo, &base, branch)?;
    let run = Run {
        home,
        repo,
        name: &name,
        model: models.chosen(ROLE).map(|m| m.model.clone()),
        base,
        axis,
    };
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
        match run.look_and_compare(&sessions, &prompt, measured) {
            // Out of the checkout as its own error, so the checkout is kept for the person.
            Err(stop) if is_tampered(&stop.error) => Err(stop.error),
            ran => Ok(ran),
        }
    });
    let checked = run.settle(ran)?;
    let findings = issues::Filer {
        forge: &forge,
        open,
        work_label: &work_label,
        base: &run.base,
        repo,
        factory_home: home.root(),
    }
    .file(checked.findings.clone());
    let recorded: Vec<Value> = findings
        .iter()
        .map(|FiledFinding { finding: f, issue }| {
            json!({ "rule": f.rule, "title": f.title, "paths": f.paths, "issue": issue })
        })
        .collect();
    let tally = run.record_checked(&checked, recorded)?;
    let count = |of: fn(&Filing) -> bool| findings.iter().filter(|f| of(&f.issue)).count();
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
        findings,
        tally,
        too_big: checked.too_big,
    })
}

/// The look's findings in a result shaped as an agent session's (`structured_output`); None
/// when it has no list of problems and findings.
#[cfg(test)]
fn findings_of(out: &Value) -> Option<Vec<SurveyFinding>> {
    serde_json::from_value(out.get("structured_output")?.clone())
        .ok()
        .map(|s: super::huolto::Surveyed| super::huolto::findings(s.findings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_capped_at_three_and_needs_a_title_a_why_and_a_spec() {
        let finding = |title: &str, spec: &str| {
            json!({"rule": "6", "title": title, "why": " It breaks.\n", "paths": ["a.rs"],
                   "evidence": "e", "cost": "c", "spec": spec})
        };
        let mut no_why = finding("No why", "body");
        no_why["why"] = json!("  ");
        let out = json!({"structured_output": {"problems": [], "findings": [
            finding("Split\n run", " ## Goal\n\nG.\n\nTouches: a.rs \n"),
            finding(" ", "body"),
            no_why,
            finding("B", "b"),
            finding("C", "c"),
            finding("D", "d"),
        ]}});
        let found = findings_of(&out).unwrap();
        let titles: Vec<&str> = found.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["Split run", "B", "C"]);
        assert_eq!(found[0].spec, "## Goal\n\nG.\n\nTouches: a.rs");
        assert_eq!(found[0].why, "It breaks.");
        let none =
            findings_of(&json!({"structured_output": {"problems": [], "findings": []}})).unwrap();
        assert!(findings_of(&json!({"structured_output": {"findings": []}})).is_none());
        assert!(none.is_empty());
        assert!(findings_of(&json!({"result": "done"})).is_none());
    }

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
            crate::hook::COMMANDS_FILE,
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
            findings: Vec::new(),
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
            json!({"axis": "desk", "survey": {"repo": "acme/app", "base": "abc", "findings": [],
                   "measure": 2.0, "new": 1, "seen": 1, "gone": 0}})
        );
        assert_eq!(
            ran(Ran::Failed { error: "e".into() }),
            json!({"axis": "desk", "error": "e"})
        );
    }
}
