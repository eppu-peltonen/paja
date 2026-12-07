//! `paja huolto` (and `paja survey`, its `design` axis): the one agent that reads the whole
//! codebase rather than one change. Every other agent in the loop sees a diff, so code that
//! drifts from a standard one reasonable change at a time is never caught there. One run checks
//! one axis of `.paja/huolto` (`huolto/axes.rs`): one fresh read-only session on the `survey`
//! role reads the default branch against the axis's standard, given what Paja measured within
//! its paths (the structure report and the churn of recent landings, `given.rs`), and drafts at
//! most three specs, worst first. Each is filed as an issue titled `Huolto: <title>` with no
//! label (`issues.rs`), so it isn't work until the person adds the work label, which is their
//! approval. When each axis is due is `due.rs`'s.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::agent::{discard, start_sandbox, ClaudeCode};
use super::checks::{builder_programs, run_measure};
use super::huolto::axes::{self, Axis, Measure, DESIGN, HUOLTO_FILE};
use super::huolto::{measured, prompt, schema, MAX_FINDINGS};
use super::session::{stopped, Access, Agent, Answer, Request};
use super::vcs::{fetch_tip, git};
use super::{is_tampered, models_on, record, repo_settings, Models, StepUsage};
use crate::ahjo::{self, CreateOptions};
use crate::forge::GhForge;
use crate::home::Home;
use crate::jono::{self, Labels};

/// A survey ran, before Huolto had axes: `{repo, base, findings, model, steps}` or `{repo, base,
/// failed: true, model, steps}`. No longer written; read as a run of the `design` axis.
pub const EV_SURVEYED: &str = "survey.ran";
/// An axis ran: `{repo, axis, base, findings: [{rule, title, paths, issue: {state, url |
/// error}}], model, steps}`, with `measured` when the axis measures with a command, or, when its
/// agent gave no usable answer, `{repo, axis, base, failed: true, model, steps}`. Kept for what
/// it found and what it spent, and read for when the axis is next due.
pub const EV_HUOLTO_RAN: &str = "huolto.ran";

mod due;
mod given;
mod issues;
pub use due::huolto_due;
pub(super) use due::survey_if_due;
use given::gather;
pub use issues::{FiledFinding, Filing};

/// The `.paja/models` role the agent runs on, and the name of its checkout.
const ROLE: &str = "survey";

/// A change worth making, as the agent found it, with its spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyFinding {
    /// The rule of the axis's standard the code breaks.
    pub rule: String,
    /// The spec's title.
    pub title: String,
    /// Why it is worth doing, in plain words for the person, who reads it first: the problem or
    /// risk found, with the files that show it, and what fixing it gains them.
    pub why: String,
    /// The files the evidence is in.
    pub paths: Vec<String>,
    /// What in those files breaks the rule.
    pub evidence: String,
    /// Which kinds of change it makes hard.
    pub cost: String,
    /// The spec's body in the drafted-spec format, ending with its `Touches:` line.
    pub spec: String,
}

/// What one axis's run returns: at most three findings, worst first, each with its issue.
#[derive(Debug, Serialize)]
pub struct Survey {
    pub repo: String,
    /// The default branch's commit the run read.
    pub base: String,
    pub findings: Vec<FiledFinding>,
    /// What the axis's `measure command` printed; left out for an axis that counts findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<f64>,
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

/// The agent's answer, as its schema shapes it.
#[derive(Deserialize)]
struct Surveyed {
    findings: Vec<SurveyFinding>,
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

/// One run of one axis of a repository: what it reads and what it records.
struct Run<'a> {
    home: &'a Home,
    repo: &'a Path,
    name: &'a str,
    base: String,
    axis: Axis,
    model: Option<String>,
}

impl Run<'_> {
    /// Record `huolto.ran` with `outcome`, the run's repository, axis, base and model added.
    fn record(&self, outcome: Value) -> Result<()> {
        let mut data = json!({
            "repo": self.name, "axis": self.axis.slug, "base": self.base, "model": self.model,
        });
        if let (Some(data), Value::Object(outcome)) = (data.as_object_mut(), outcome) {
            data.extend(outcome);
        }
        record(self.home, EV_HUOLTO_RAN, data).map(|_| ())
    }

    /// The error of a run that gave no usable answer, recorded as failed when it `spent`
    /// anything, so the log has what it cost.
    fn failed(&self, spent: Option<&StepUsage>, why: String) -> anyhow::Error {
        if let Some(used) = spent {
            let _ = self.record(json!({ "failed": true, "steps": [used] }));
        }
        let slug = &self.axis.slug;
        anyhow!(
            "Paja couldn't check {} along Huolto's `{slug}` axis: {why}; try `paja huolto \
             --axis {slug}` again",
            self.name
        )
    }

    /// What the axis's `measure command` prints in the checkout at `dir`; None for an axis
    /// that counts findings.
    fn measure(&self, dir: &Path) -> Result<Option<f64>> {
        let Measure::Command(command) = &self.axis.measure else {
            return Ok(None);
        };
        let printed = run_measure(dir, command)?;
        measured(&printed).map(Some).ok_or_else(|| {
            anyhow!(
                "the measure `{}` of axis `{}` printed no number on its last line; make it print \
                 one, or change the axis's `measure` line in {HUOLTO_FILE}",
                command.join(" "),
                self.axis.slug
            )
        })
    }

    /// Measure, then run the survey agent, in its own checkout of the default branch, removed
    /// after.
    fn session(
        &self,
        agent: &dyn Agent,
        models: &Models,
        prompt: &str,
    ) -> Result<(Answer, Option<f64>)> {
        let (home, repo, base) = (self.home, self.repo, self.base.as_str());
        let env_name = jono::env_name_for(self.name, ROLE);
        let branch = format!("refs/heads/paja/{env_name}");
        let env = match ahjo::get(home, &env_name) {
            Ok(env) if !ahjo::belongs_to(home, &env, repo)? => bail!(
                "environment {env_name} belongs to the repository at {}, not {}; two \
                 repositories got the same survey name, so remove it with `paja env remove \
                 {env_name}` if it is stale",
                env.repo.display(),
                repo.display()
            ),
            Ok(env) => env,
            Err(_) => {
                let left = git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_ok();
                ahjo::create(
                    home,
                    CreateOptions {
                        name: &env_name,
                        repo,
                        base: if left { None } else { Some(base) },
                    },
                )?
            }
        };
        let result = discard(&env, base).and_then(|()| {
            // Measured first, so a broken measure spends no agent session.
            let measured = self.measure(&env.path)?;
            let schema = schema();
            let request =
                Request::new(&env, base, models, ROLE, prompt, Access::Read).schema(&schema);
            Ok((agent.run(&request)?.finished()?, measured))
        });
        if !matches!(&result, Err(err) if is_tampered(err)) {
            // The survey's checkout holds nothing: removed, so the next survey starts fresh.
            if ahjo::remove(home, &env_name, true).is_ok() {
                let _ = git(repo, &["branch", "-q", "-D", &format!("paja/{env_name}")]);
            }
        }
        result
    }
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
    let (out, measured) = match run.session(&agent, &models, &prompt(&run.axis, &given)) {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => {
            let spent = stopped(&err).and_then(|answer| answer.spent.as_ref());
            return Err(run.failed(spent, format!("{err:#}")));
        }
    };
    let used = out.spent.clone().unwrap_or_default();
    let Some(findings) = out.output::<Surveyed>().and_then(Result::ok).map(findings) else {
        return Err(run.failed(Some(&used), "the agent gave no list of findings".into()));
    };
    let findings = issues::Filer {
        forge: &forge,
        open,
        work_label: &work_label,
        base: &run.base,
        repo,
        factory_home: home.root(),
    }
    .file(findings);
    let recorded: Vec<Value> = findings
        .iter()
        .map(|FiledFinding { finding: f, issue }| {
            json!({ "rule": f.rule, "title": f.title, "paths": f.paths, "issue": issue })
        })
        .collect();
    let mut outcome = json!({ "findings": recorded, "steps": [used] });
    if let Some(measured) = measured {
        outcome["measured"] = json!(measured);
    }
    run.record(outcome)?;
    let count = |of: fn(&Filing) -> bool| findings.iter().filter(|f| of(&f.issue)).count();
    let filed = count(|i| matches!(i, Filing::Filed { .. }));
    let failed = count(|i| matches!(i, Filing::Failed { .. }));
    if filed + failed > 0 {
        let notice = crate::posti::Notice::surveyed(&name, filed, failed, &work_label);
        crate::posti::send(home, repo, &notice);
    }
    Ok(Survey {
        base: run.base,
        repo: name,
        findings,
        measured,
    })
}

/// The agent's findings, at most [`MAX_FINDINGS`], those without a title, a why or a spec left
/// out: a finding that can't say why it is worth doing isn't.
fn findings(surveyed: Surveyed) -> Vec<SurveyFinding> {
    surveyed
        .findings
        .into_iter()
        .filter(|f| {
            [&f.title, &f.why, &f.spec]
                .iter()
                .all(|t| !t.trim().is_empty())
        })
        .map(|f| SurveyFinding {
            title: f.title.split_whitespace().collect::<Vec<_>>().join(" "),
            why: f.why.trim().to_string(),
            spec: f.spec.trim().to_string(),
            ..f
        })
        .take(MAX_FINDINGS)
        .collect()
}

/// The [`findings`] in a result shaped as an agent session's (`structured_output`); None when it
/// has no list.
#[cfg(test)]
fn findings_of(out: &Value) -> Option<Vec<SurveyFinding>> {
    serde_json::from_value(out.get("structured_output")?.clone())
        .ok()
        .map(findings)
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
        let out = json!({"structured_output": {"findings": [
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
        let none = findings_of(&json!({"structured_output": {"findings": []}})).unwrap();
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
        };
        assert_eq!(
            ran(Ran::Surveyed { survey }),
            json!({"axis": "desk", "survey": {"repo": "acme/app", "base": "abc", "findings": []}})
        );
        assert_eq!(
            ran(Ran::Failed { error: "e".into() }),
            json!({"axis": "desk", "error": "e"})
        );
    }
}
