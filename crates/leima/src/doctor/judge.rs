//! What `leima doctor` concludes from what it read: one finding per part of the set-up. Takes
//! data and returns data; [`super::doctor`] reads git, runs the hook and asks GitHub.

use serde::Serialize;

use crate::forge::BranchRead;
use crate::init::{settings, workflow};
use crate::kaava::{self, Kaava};

/// The part of the set-up a finding is about, in the order the report lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    /// The standard parses on the default branch.
    Standard,
    /// The hook is registered and passes its self-test in open mode.
    Hook,
    /// The settings and the workflow are protected or high risk.
    Guarded,
    /// A CI job runs `leima check` on pull requests, with no condition.
    Ci,
    /// The default branch is protected on GitHub, else the hook is the gate.
    Branch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Worth knowing, not a failure.
    Note,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub part: Part,
    pub status: Status,
    pub detail: String,
    /// What to do, for a note or a failure.
    pub fix: Option<String>,
}

fn ok(part: Part, detail: impl Into<String>) -> Finding {
    Finding {
        part,
        status: Status::Ok,
        detail: detail.into(),
        fix: None,
    }
}

fn not(part: Part, status: Status, detail: impl Into<String>, fix: impl Into<String>) -> Finding {
    Finding {
        part,
        status,
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

/// The default branch's standard: read, or why not and which file to fix.
pub fn standard(on: &str, read: &Result<Kaava, kaava::Unreadable>) -> Finding {
    match read {
        Ok(kaava) => ok(
            Part::Standard,
            format!(
                "the standard on {on} parses, from {}/ ({} check(s))",
                kaava.folder.name(),
                kaava.checks.len()
            ),
        ),
        Err(why) => not(
            Part::Standard,
            Status::Failed,
            format!("the standard on {on} doesn't parse: {why}"),
            match &why.path {
                Some(path) => format!(
                    "fix {path} on a branch and land that change (`leima kaava` shows the \
                     standard)"
                ),
                None => "fix the standard as the error says, on a branch, and land that change \
                         (`leima kaava` shows it)"
                    .to_string(),
            },
        ),
    }
}

/// The settings on the default branch (None when missing) and, when the hook is registered,
/// how its self-test went (Err with what it let through or blocked wrongly).
pub fn hook(
    on: &str,
    settings_text: Option<&str>,
    self_test: Option<&Result<(), String>>,
) -> Finding {
    let registered = match settings::registered(settings_text) {
        Ok(registered) => registered,
        Err(err) => {
            return not(
                Part::Hook,
                Status::Failed,
                format!("{err:#}"),
                "fix the file on a branch",
            )
        }
    };
    if !registered.pre_tool_use {
        return not(
            Part::Hook,
            Status::Failed,
            format!(
                "{} on {on} doesn't run `{}` before each tool call",
                settings::PATH,
                settings::PRE_TOOL_USE
            ),
            "run `leima init` and land what it adds to the settings",
        );
    }
    match self_test {
        Some(Err(why)) => not(
            Part::Hook,
            Status::Failed,
            format!("the hook failed its self-test in open mode: {why}"),
            "install `leima` where the harness finds it (on PATH), and run `leima doctor` again",
        ),
        _ if !registered.stop => not(
            Part::Hook,
            Status::Note,
            format!("the hook is registered, but not `{}`", settings::STOP),
            "run `leima init` to add the stop hook, which runs the quick checks",
        ),
        _ => ok(
            Part::Hook,
            "the hook is registered and passes its self-test in open mode",
        ),
    }
}

/// The paths [`guarded`] judges: the harness's settings when the commit has them
/// (`has_settings`), and each workflow's (`workflows`, each its path and text).
pub fn guarded_paths(has_settings: bool, workflows: &[(String, String)]) -> Vec<String> {
    let settings = has_settings.then(|| settings::PATH.to_string());
    settings
        .into_iter()
        .chain(workflows.iter().map(|(path, _)| path.clone()))
        .collect()
}

/// Whether `paths` (from [`guarded_paths`]) are high risk, or named protected, by the
/// standard's own lists: the reviewers guard those where the hook doesn't run.
pub fn guarded(kaava: &Kaava, paths: &[String]) -> Finding {
    let bare: Vec<String> = paths
        .iter()
        .filter(|path| {
            let named = |part: &str| kaava.protected.iter().any(|n| n.eq_ignore_ascii_case(part));
            !kaava::is_high_risk(path, &kaava.high_risk) && !path.split('/').any(named)
        })
        .cloned()
        .collect();
    if bare.is_empty() {
        return ok(
            Part::Guarded,
            "the settings and the workflows are protected or high risk",
        );
    }
    not(
        Part::Guarded,
        Status::Failed,
        format!("neither protected nor high risk: {}", bare.join(", ")),
        format!(
            "add `.claude/` and `.github/` to {}",
            kaava.path(kaava::File::HighRisk)
        ),
    )
}

/// The jobs that run `leima check` in `workflows` (each its path and text).
pub fn ci(workflows: &[(String, String)]) -> Finding {
    let mut conditioned = Vec::new();
    for (path, text) in workflows {
        let read = workflow::read(text);
        if !read.on_pull_request {
            continue;
        }
        for job in read.jobs {
            match job.condition {
                None => {
                    return ok(
                        Part::Ci,
                        format!(
                            "{path} runs `leima check` on every pull request ({})",
                            job.name
                        ),
                    )
                }
                Some(condition) => conditioned.push(format!("{path}: {} if {condition}", job.name)),
            }
        }
    }
    if conditioned.is_empty() {
        return not(
            Part::Ci,
            Status::Failed,
            "no CI job runs `leima check` on pull requests",
            format!(
                "run `leima init` and land the workflow it writes ({})",
                workflow::PATH
            ),
        );
    }
    not(
        Part::Ci,
        Status::Failed,
        format!(
            "the job that runs `leima check` has a condition, so a pull request can skip it: {}",
            conditioned.join("; ")
        ),
        "take the `if:` off the job, so it runs and reports on every pull request",
    )
}

/// Whether GitHub protects the default branch `on`; when it can't be read or doesn't, the hook
/// is the gate: a note, never a failure.
pub fn branch(on: &str, read: &BranchRead) -> Finding {
    if read.rules.pull_request {
        return ok(
            Part::Branch,
            format!("GitHub takes changes to {on} only through pull requests"),
        );
    }
    let why = match read.unreadable.first() {
        Some(err) => format!("GitHub's rules for {on} can't be read ({err})"),
        None => format!("GitHub lets a push reach {on} without a pull request"),
    };
    not(
        Part::Branch,
        Status::Note,
        format!("{why}; the hook is the gate, which stops a session's push but not a person's"),
        format!(
            "protect {on} on GitHub (a rule that requires a pull request), if the plan allows it"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conditioned_job_fails_and_one_without_passes() {
        let gate = "on:\n  pull_request:\njobs:\n  gate:\n    steps:\n      - run: leima check\n";
        let iffy = "on:\n  pull_request:\njobs:\n  gate:\n    if: false\n    steps:\n      - run: leima check\n";
        let at = |text: &str| vec![("w.yml".to_string(), text.to_string())];
        assert_eq!(ci(&at(gate)).status, Status::Ok);
        let failed = ci(&at(iffy));
        assert_eq!(failed.status, Status::Failed);
        assert!(failed.detail.contains("gate if false"), "{failed:?}");
        assert_eq!(ci(&[]).status, Status::Failed);
    }

    #[test]
    fn no_hook_fails_and_a_failed_self_test_names_the_fix() {
        assert_eq!(hook("main", None, None).status, Status::Failed);
        let text = settings::with_hooks(None).unwrap().unwrap();
        assert_eq!(hook("main", Some(&text), Some(&Ok(()))).status, Status::Ok);
        let failed = hook("main", Some(&text), Some(&Err("let a push through".into())));
        assert!(failed.fix.unwrap().contains("PATH"));
    }

    #[test]
    fn an_unprotected_branch_is_a_note() {
        let read = BranchRead::default();
        assert_eq!(branch("main", &read).status, Status::Note);
    }
}
