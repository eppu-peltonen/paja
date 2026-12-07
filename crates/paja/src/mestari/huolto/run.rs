//! One run of one axis: what it reads, the checkout its sessions run in, its measure, and what it
//! records.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::record::{At, Decided, Tally, EV_HUOLTO_RAN};
use super::steps::Checked;
use super::{problems, ROLE};
use crate::ahjo::{self, CreateOptions, Env};
use crate::home::Home;
use crate::jono;
use crate::mestari::agent::discard;
use crate::mestari::checks::run_measure;
use crate::mestari::huolto::axes::{Axis, Measure, HUOLTO_FILE};
use crate::mestari::huolto::measured;
use crate::mestari::vcs::git;
use crate::mestari::{is_tampered, StepUsage};

/// One run of one axis of a repository: what it reads and what it records.
pub(in crate::mestari) struct Run<'a> {
    pub(in crate::mestari) home: &'a Home,
    pub(in crate::mestari) repo: &'a Path,
    pub(in crate::mestari) name: &'a str,
    pub(in crate::mestari) base: String,
    pub(in crate::mestari) axis: Axis,
    pub(in crate::mestari) model: Option<String>,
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
        crate::mestari::record(self.home, EV_HUOLTO_RAN, data)
    }

    /// Record a run that `checked` its axis: what it decided about each problem, then
    /// `huolto.ran` with its `findings` as filed, what each session spent and the run's tally.
    pub(in crate::mestari) fn record_checked(
        &self,
        checked: &Checked,
        findings: Vec<Value>,
    ) -> Result<Tally> {
        let decided = checked.decided.clone().unwrap_or_default();
        if checked.decided.is_some() {
            let at = At {
                repo: self.name,
                axis: &self.axis.slug,
                base: &self.base,
            };
            problems::write(self.home, &at, &decided)?;
        }
        let tally = Decided::tally(&decided, checked.measure);
        let mut outcome = serde_json::to_value(&tally)?;
        outcome["findings"] = json!(findings);
        outcome["steps"] = json!(checked.spent);
        if let Some(why) = &checked.too_big {
            outcome["too_big"] = json!(why);
        }
        self.record(outcome)?;
        Ok(tally)
    }

    /// The error of a run that gave no usable answer, recorded as failed when its sessions
    /// `spent` anything, so the log has what it cost.
    pub(in crate::mestari) fn failed(&self, spent: &[StepUsage], why: String) -> anyhow::Error {
        if !spent.is_empty() {
            let _ = self.record(json!({ "failed": true, "steps": spent }));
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
    pub(in crate::mestari) fn measure(&self, dir: &Path) -> Result<Option<f64>> {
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

    /// `work` in the run's own checkout of the default branch, removed after.
    pub(in crate::mestari) fn in_checkout<T>(
        &self,
        work: impl FnOnce(&Env) -> Result<T>,
    ) -> Result<T> {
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
        let result = discard(&env, base).and_then(|()| work(&env));
        if !matches!(&result, Err(err) if is_tampered(err)) {
            // The survey's checkout holds nothing: removed, so the next survey starts fresh.
            if ahjo::remove(home, &env_name, true).is_ok() {
                let _ = git(repo, &["branch", "-q", "-D", &format!("paja/{env_name}")]);
            }
        }
        result
    }
}
