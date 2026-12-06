//! `paja survey`: the one agent that reads the whole codebase rather than one change. Every
//! other agent in the loop sees a diff, so structure that decays one reasonable change at a
//! time is never caught there. One fresh read-only session on the `survey` role reads the
//! default branch against the project's design rules, given what Paja measured there (the
//! structure report and the churn of recent landings), and drafts at most three refactor specs,
//! worst first. Each is filed as an issue titled `Survey: <title>` with no label (`issues.rs`),
//! so it isn't work until the person adds the work label, which is their approval.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::agent::{discard, start_sandbox, ClaudeCode};
use super::huolto::{prompt, schema, MAX_FINDINGS};
use super::session::{stopped, Access, Agent, Answer, Request};
use super::vcs::{fetch_tip, git};
use super::{is_tampered, models_on, record, repo_settings, Models, StepUsage};
use crate::ahjo::{self, CreateOptions};
use crate::forge::GhForge;
use crate::home::Home;
use crate::jono::{self, Labels};

/// A survey ran: `{repo, base, findings: [{rule, title, paths, issue: {state, url | error}}],
/// model, steps}`, or, when its
/// agent gave no usable answer, `{repo, base, failed: true, model, steps}`. Kept for what it
/// found and what it spent; no state is derived from it.
pub const EV_SURVEYED: &str = "survey.ran";

mod due;
mod given;
mod issues;
pub(super) use due::survey_if_due;
use given::measure;
pub use issues::{FiledFinding, Filing};

/// The `.paja/models` role the agent runs on, and the name of its checkout.
const ROLE: &str = "survey";

/// A refactor worth doing, as the agent found it, with its spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyFinding {
    /// The design rule the code breaks.
    pub rule: String,
    /// The spec's title.
    pub title: String,
    /// The files the evidence is in.
    pub paths: Vec<String>,
    /// What in those files breaks the rule.
    pub evidence: String,
    /// Which kinds of change it makes hard.
    pub cost: String,
    /// The spec's body in the drafted-spec format, ending with its `Touches:` line.
    pub spec: String,
}

/// What `paja survey` returns: at most three findings, worst first, each with its issue.
#[derive(Debug, Serialize)]
pub struct Survey {
    pub repo: String,
    /// The default branch's commit the survey read.
    pub base: String,
    pub findings: Vec<FiledFinding>,
}

/// The agent's answer, as its schema shapes it.
#[derive(Deserialize)]
struct Surveyed {
    findings: Vec<SurveyFinding>,
}

/// Survey the repository checked out at `repo`: one read-only agent reads its default branch
/// and drafts at most three refactor specs, each filed as an unlabelled `Survey:` issue unless
/// an open one has it. Recorded as `survey.ran` and, when it filed any, told through Posti.
pub fn survey(home: &Home, repo: &Path) -> Result<Survey> {
    let repo = std::path::absolute(repo)?;
    ahjo::ensure_untampered(home, &repo)?;
    let name = jono::repo_name(home, &repo)?;
    let Some(_lock) = home.try_survey_lock(&name)? else {
        bail!("a survey of {name} is already running; wait for it to finish, then survey again");
    };
    survey_holding(home, &repo, name)
}

/// [`survey`] of `repo`, named `name`, holding its survey lock.
fn survey_holding(home: &Home, repo: &Path, name: String) -> Result<Survey> {
    let repo = repo.to_path_buf();
    let settings = repo_settings(home, &repo)?;
    let branch = settings.branch.as_str();
    let base = fetch_tip(&repo, branch).with_context(|| {
        format!(
            "fetching origin/{branch}; check the network and that `origin` is the GitHub \
             repository"
        )
    })?;
    let ok = ahjo::untampered(home, &repo)?;
    let forge = GhForge::new(home, &ok);
    let open = issues::open(&forge)
        .context("listing the open `Survey:` issues; check `gh auth status`")?;
    let work_label = Labels::of_default_branch(&ok)?.work;
    let (mut titles, more) = issues::open_titles(&open);
    if more > 0 {
        titles.push(format!("(and {more} older ones not shown)"));
    }
    let given = measure(&repo, &base, branch, titles)?;
    let models = models_on(home, &name, &repo, &base, branch)?;
    let model = models.chosen(ROLE).map(|m| m.model.clone());
    let _sandbox = crate::sandbox::enter(start_sandbox(home, &repo, &base)?);
    // A survey without an answer still spent: recorded as failed, so the log has what it cost.
    let failed = |spent: Option<&StepUsage>, why: String| -> anyhow::Error {
        if let Some(used) = spent {
            let _ = record(
                home,
                EV_SURVEYED,
                json!({ "repo": name, "base": base, "failed": true, "model": model, "steps": [used] }),
            );
        }
        anyhow!("Paja couldn't survey {name}: {why}; try `paja survey` again")
    };
    let agent = ClaudeCode::new(home);
    let out = match session(&agent, home, &repo, &name, &base, &models, &prompt(&given)) {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => {
            let spent = stopped(&err).and_then(|answer| answer.spent.as_ref());
            return Err(failed(spent, format!("{err:#}")));
        }
    };
    let used = out.spent.clone().unwrap_or_default();
    let Some(findings) = out.output::<Surveyed>().and_then(Result::ok).map(findings) else {
        return Err(failed(
            Some(&used),
            "the agent gave no list of findings".into(),
        ));
    };
    let findings = issues::Filer {
        forge: &forge,
        open,
        work_label: &work_label,
        base: &base,
        repo: &repo,
        factory_home: home.root(),
    }
    .file(findings);
    let recorded: Vec<Value> = findings
        .iter()
        .map(|FiledFinding { finding: f, issue }| {
            json!({ "rule": f.rule, "title": f.title, "paths": f.paths, "issue": issue })
        })
        .collect();
    record(
        home,
        EV_SURVEYED,
        json!({ "repo": name, "base": base, "findings": recorded, "model": model, "steps": [used] }),
    )?;
    let count = |of: fn(&Filing) -> bool| findings.iter().filter(|f| of(&f.issue)).count();
    let filed = count(|i| matches!(i, Filing::Filed { .. }));
    let failed = count(|i| matches!(i, Filing::Failed { .. }));
    if filed + failed > 0 {
        let notice = crate::posti::Notice::surveyed(&name, filed, failed, &work_label);
        crate::posti::send(home, &repo, &notice);
    }
    Ok(Survey {
        repo: name,
        base,
        findings,
    })
}

/// The agent's findings, at most [`MAX_FINDINGS`], those without a title or a spec left out.
fn findings(surveyed: Surveyed) -> Vec<SurveyFinding> {
    surveyed
        .findings
        .into_iter()
        .filter(|f| !f.title.trim().is_empty() && !f.spec.trim().is_empty())
        .map(|f| SurveyFinding {
            title: f.title.split_whitespace().collect::<Vec<_>>().join(" "),
            spec: f.spec.trim().to_string(),
            ..f
        })
        .take(MAX_FINDINGS)
        .collect()
}

/// Run the survey agent in its own checkout of the default branch, removed after.
fn session(
    agent: &dyn Agent,
    home: &Home,
    repo: &Path,
    name: &str,
    base: &str,
    models: &Models,
    prompt: &str,
) -> Result<Answer> {
    let env_name = jono::env_name_for(name, ROLE);
    let branch = format!("refs/heads/paja/{env_name}");
    let env = match ahjo::get(home, &env_name) {
        Ok(env) if !ahjo::belongs_to(home, &env, repo)? => bail!(
            "environment {env_name} belongs to the repository at {}, not {}; two repositories \
             got the same survey name, so remove it with `paja env remove {env_name}` if it is \
             stale",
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
        let schema = schema();
        let request = Request::new(&env, base, models, ROLE, prompt, Access::Read).schema(&schema);
        agent.run(&request)?.finished()
    });
    if !matches!(&result, Err(err) if is_tampered(err)) {
        // The survey's checkout holds nothing: removed, so the next survey starts fresh.
        if ahjo::remove(home, &env_name, true).is_ok() {
            let _ = git(repo, &["branch", "-q", "-D", &format!("paja/{env_name}")]);
        }
    }
    result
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
    fn the_answer_is_capped_at_three_and_needs_a_title_and_a_spec() {
        let finding = |title: &str, spec: &str| {
            json!({"rule": "6", "title": title, "paths": ["a.rs"], "evidence": "e",
                   "cost": "c", "spec": spec})
        };
        let out = json!({"structured_output": {"findings": [
            finding("Split\n run", " ## Goal\n\nG.\n\nTouches: a.rs \n"),
            finding(" ", "body"),
            finding("B", "b"),
            finding("C", "c"),
            finding("D", "d"),
        ]}});
        let found = findings_of(&out).unwrap();
        let titles: Vec<&str> = found.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["Split run", "B", "C"]);
        assert_eq!(found[0].spec, "## Goal\n\nG.\n\nTouches: a.rs");
        let none = findings_of(&json!({"structured_output": {"findings": []}})).unwrap();
        assert!(none.is_empty());
        assert!(findings_of(&json!({"result": "done"})).is_none());
    }

    #[test]
    fn the_surveys_checkout_has_a_name_a_person_cant_take() {
        let name = jono::env_name_for("acme/app", ROLE);
        assert!(name.ends_with("-survey"), "{name}");
        assert!(ahjo::is_paja_name(&name), "{name}");
        assert!(!ahjo::is_paja_name("survey"));
        assert!(!ahjo::is_paja_name("app-abcdeg-survey"));
    }
}
