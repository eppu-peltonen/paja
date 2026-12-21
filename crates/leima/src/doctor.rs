//! `leima doctor`: whether a repository's set-up holds, part by part ([`judge::Part`]), read
//! from its default branch. It changes nothing. The reading is here; what each part's finding
//! is, is [`judge`]'s.

pub mod judge;

use std::path::Path;
use std::process::Stdio;

use anyhow::{bail, Result};
use serde::Serialize;

use crate::forge::Forge;
use crate::git::{self, Kind};
use crate::init::{settings, workflow};
pub use judge::{Finding, Part, Status};

/// What `leima doctor` found.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The default branch read.
    pub on: String,
    pub findings: Vec<Finding>,
    /// No part failed (notes don't count).
    pub holds: bool,
}

/// The paths [`judge::guarded`] judges on `commit` of the repository at `repo`.
pub fn guarded_paths(repo: &Path, commit: &str) -> Result<Vec<String>> {
    let has_settings = git::show_at(repo, commit, settings::PATH)?.is_some();
    Ok(judge::guarded_paths(
        has_settings,
        &workflows(repo, commit)?,
    ))
}

/// The workflows on `commit` of the repository at `repo`, each its path and text, as the
/// checks of [`judge`] that read them take them.
fn workflows(repo: &Path, commit: &str) -> Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for listed in git::listed(repo, commit, &[workflow::FOLDER])? {
        let yaml = listed.path.ends_with(".yml") || listed.path.ends_with(".yaml");
        if listed.kind == Kind::File && yaml {
            if let Some(text) = git::show_at(repo, commit, &listed.path)? {
                found.push((listed.path, text));
            }
        }
    }
    Ok(found)
}

/// The hook's self-test in open mode, run as the harness runs it for a session (`leima hook`
/// through the hook shell), in a scratch worktree detached at the default branch's `commit`,
/// since open mode refuses every call of a session on the default branch itself: what it must
/// block it blocks, and a read-only call it lets through, so a hook that can't start (and so
/// blocks everything) fails. The worktree is removed after.
fn self_test(repo: &Path, commit: &str, default: &str) -> Result<(), String> {
    let common = git::common_dir(repo).map_err(|err| format!("{err:#}"))?;
    let scratch = common
        .join("leima")
        .join("tmp")
        .join(format!("doctor-{}", std::process::id()));
    let place = scratch.display().to_string();
    git::stdout_of(repo, &["worktree", "add", "-q", "--detach", &place, commit])
        .map_err(|err| format!("making a scratch worktree for the self-test: {err:#}"))?;
    let tested = self_test_in(&scratch, default);
    let removed = git::stdout_of(repo, &["worktree", "remove", "--force", &place]);
    tested?;
    removed
        .map(|_| ())
        .map_err(|err| format!("removing {place}: {err:#}; run `git worktree prune`"))
}

/// [`self_test`]'s calls, in the worktree at `scratch`.
fn self_test_in(scratch: &Path, default: &str) -> Result<(), String> {
    const SESSION: &str = "leima-doctor";
    let (blocked, _) = crate::hook::self_test_open(scratch, "", default, SESSION);
    let mut calls: Vec<(String, i32)> = blocked.into_iter().map(|b| (b, 2)).collect();
    calls.push((crate::hook::self_test_open_allowed(scratch, SESSION), 0));
    for (input, want) in calls {
        let (code, said) = run_hook(scratch, &input).map_err(|err| format!("{err:#}"))?;
        if code != Some(want) {
            let what = if want == 0 { "blocked" } else { "let through" };
            return Err(format!(
                "`{}` {what} the call {input} (exit {code:?}): {}",
                settings::PRE_TOOL_USE,
                said.trim()
            ));
        }
    }
    Ok(())
}

/// The registered hook's exit code for one call, and what it said on stderr.
fn run_hook(repo: &Path, input: &str) -> Result<(Option<i32>, String)> {
    let mut cmd = crate::platform::hook_shell(settings::PRE_TOOL_USE)?;
    cmd.current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let output = crate::platform::output_until_stopped_with_input(
        &mut cmd,
        Some(input.as_bytes().to_vec()),
    )?;
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((output.status.code(), said))
}

/// Check the set-up of the repository whose checkout is at `repo`, asking `forge` for the
/// default branch's rules.
pub fn doctor(repo: &Path, forge: &dyn Forge) -> Result<Report> {
    let Some((commit, on)) = git::default_branch(repo, None)? else {
        bail!(
            "{} has no default branch (no origin/HEAD, origin/main or main); fetch it (`git \
             fetch origin`) and run `leima doctor` again",
            repo.display()
        );
    };
    let name = git::default_branch_name(repo)?;
    let read = crate::kaava::read(repo, &commit, &on);
    let mut findings = vec![judge::standard(&on, &read)];
    let settings_text = git::show_at(repo, &commit, settings::PATH)?;
    let registered = settings::registered(settings_text.as_deref());
    let tested = registered
        .is_ok_and(|r| r.pre_tool_use)
        .then(|| self_test(repo, &commit, &name));
    findings.push(judge::hook(&on, settings_text.as_deref(), tested.as_ref()));
    let workflows = workflows(repo, &commit)?;
    if let Ok(kaava) = &read {
        let paths = judge::guarded_paths(settings_text.is_some(), &workflows);
        findings.push(judge::guarded(kaava, &paths));
    }
    findings.push(judge::ci(&workflows));
    findings.push(judge::branch(&name, &forge.branch_rules(&name)));
    let holds = findings.iter().all(|f| f.status != Status::Failed);
    Ok(Report {
        on,
        findings,
        holds,
    })
}

/// The report as text: one line a part, with the fix under each that needs one.
pub fn describe(report: &Report) -> String {
    let mut text = format!(
        "Leima's set-up on {} {}:",
        report.on,
        if report.holds {
            "holds"
        } else {
            "doesn't hold"
        }
    );
    for finding in &report.findings {
        let status = match finding.status {
            Status::Ok => "ok",
            Status::Note => "note",
            Status::Failed => "FAILED",
        };
        let part = serde_json::to_value(finding.part).unwrap_or_default();
        text.push_str(&format!(
            "\n  {status:<6} {}: {}",
            part.as_str().unwrap_or_default(),
            finding.detail
        ));
        if let Some(fix) = &finding.fix {
            text.push_str(&format!("\n         fix: {fix}"));
        }
    }
    text
}
