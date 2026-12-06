//! The pull request `paja init` opens: writes the proposed files in the temporary worktree of the
//! default branch, creates the labels, commits, pushes `paja/init` and opens the pull request, with
//! the body a person reviews it by.

use std::path::Path;

use anyhow::{bail, Context, Result};

use super::claude::{claude_file, CLAUDE_FILE};
use super::files::{checks_file, commands_file, high_risk_file, protected_file};
use super::{
    create_labels, find_stacks, git, shape, structure_file, table, workflow_file, Detected,
    Options, Report, Source, BRANCH, CHECKS_FILE, CI_FILE, COMMANDS_FILE, HIGH_RISK_FILE, MODELS,
    MODELS_FILE, WORKFLOW_FILE,
};
use crate::ahjo;
use crate::home::Home;
use crate::jono::{Labels, LABELS_FILE};
use crate::structure::STRUCTURE_FILE;

/// What the pull request body shows for review: what the agent found, each item with the file
/// that backs it, and what was dropped.
fn review_section(d: &Detected) -> String {
    let mut text = String::new();
    if d.checks.iter().any(|c| c.source == Source::Agent) {
        text.push_str("\n\nThe init agent proposed these, each backed by a file on the default branch. Review them here before merging.\n\nChecks (`.paja/checks`):\n");
        for check in &d.checks {
            match &check.file {
                Some(file) => text.push_str(&format!("- `{}` (from `{file}`)\n", check.command)),
                None => text.push_str(&format!("- `{}`\n", check.command)),
            }
        }
    }
    let env = &d.environment;
    if d.fallback.is_none()
        && (!env.stacks.is_empty() || !env.toolchains.is_empty() || !env.services.is_empty())
    {
        text.push_str("\nEnvironment:\n");
        for s in &env.stacks {
            text.push_str(&format!(
                "- stack `{}` in `{}` (`{}`)\n",
                s.name, s.dir, s.file
            ));
        }
        for t in &env.toolchains {
            text.push_str(&format!(
                "- toolchain `{} {}` (`{}`)\n",
                t.name, t.version, t.file
            ));
        }
        for s in &env.services {
            match &s.image {
                Some(image) => text.push_str(&format!(
                    "- service `{}`, image `{image}` (`{}`)\n",
                    s.name, s.file
                )),
                None => text.push_str(&format!("- service `{}` (`{}`)\n", s.name, s.file)),
            }
        }
    }
    if !d.dropped.is_empty() {
        text.push_str("\nDropped, because Paja could not back them up:\n");
        for item in &d.dropped {
            text.push_str(&format!("- {}: {}\n", item.item, item.reason));
        }
    }
    if let Some(why) = &d.fallback {
        text.push_str(&format!("\nNote: {why}.\n"));
    }
    text
}

/// The URL of the open pull request from this repository's `paja/init` into `branch`, if there
/// is one. A fork's branch of the same name never counts: Paja didn't push it. An error when
/// GitHub can't say.
pub(super) fn open_pull_request(ok: &ahjo::Untampered, branch: &str) -> Result<Option<String>> {
    let out = crate::forge::gh(
        ok,
        &[
            "pr",
            "list",
            "--head",
            BRANCH,
            "--base",
            branch,
            "--state",
            "open",
            "--json",
            "url,isCrossRepository,baseRefName",
        ],
    )?;
    let list: Vec<serde_json::Value> = serde_json::from_str(out.trim()).with_context(|| {
        format!(
            "reading the pull requests from {BRANCH} (`gh pr list` answered {:?}); check `gh \
             auth status`",
            out.trim()
        )
    })?;
    Ok(list
        .iter()
        .find(|pr| {
            pr["isCrossRepository"] == serde_json::Value::Bool(false)
                && pr["baseRefName"].as_str() == Some(branch)
        })
        .and_then(|pr| pr["url"].as_str())
        .map(str::to_string))
}

#[expect(clippy::too_many_lines, reason = "split: files, labels, push, PR")]
pub(super) fn prepare_and_open(
    home: &Home,
    ok: &ahjo::Untampered,
    top: &Path,
    work: &Path,
    branch: &str,
    base: &str,
    options: Options,
) -> Result<Report> {
    let labels = match std::fs::read_to_string(work.join(LABELS_FILE)) {
        Ok(text) => Labels::parse(&text)?,
        Err(_) => Labels::default(),
    };
    let (stacks, d) = find_stacks(home, top, work, base, branch, options)?;

    let mut files: Vec<(&str, String)> = vec![
        (CHECKS_FILE, checks_file(&d)),
        (COMMANDS_FILE, commands_file(&d)),
        (MODELS_FILE, MODELS.to_string()),
        (HIGH_RISK_FILE, high_risk_file(&stacks)),
        (crate::hook::PROTECTED_FILE, protected_file(&stacks)),
        (STRUCTURE_FILE, structure_file(&stacks)),
    ];
    let existing_claude = std::fs::read_to_string(work.join(CLAUDE_FILE)).ok();
    // Named after the person's checkout, not the temporary worktree.
    if let Some(text) = claude_file(top, existing_claude, &d, &labels) {
        files.push((CLAUDE_FILE, text));
    }
    let has_workflows = std::fs::read_dir(work.join(".github/workflows")).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            matches!(
                e.path().extension().and_then(|x| x.to_str()),
                Some("yml" | "yaml")
            )
        })
    });
    let ci = if has_workflows {
        "existing"
    } else if options.ci && !d.checks.is_empty() {
        files.push((WORKFLOW_FILE, workflow_file(&stacks, &d)));
        "workflow"
    } else {
        files.push((CI_FILE, "none\n".to_string()));
        "none"
    };
    // On a repository already set up (`--force`), only what is missing is added; `CLAUDE.md`
    // gets the section it lacks, or loses the rules an older `paja init` wrote into it.
    files.retain(|(path, _)| *path == CLAUDE_FILE || !work.join(path).exists());
    let structure = files
        .iter()
        .find(|(path, _)| *path == STRUCTURE_FILE)
        .map(|(_, text)| text.clone());
    for (path, text) in &files {
        let target = work.join(path);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        std::fs::write(&target, text).with_context(|| format!("writing {}", target.display()))?;
    }

    // The label first: a failure here (no permission) stops before anything is pushed.
    let labels_created = create_labels(&crate::forge::GhForge::new(home, ok), None, &labels)?;

    git(work, &["add", "-A"])?;
    if git(work, &["status", "--porcelain"])?.is_empty() {
        bail!(
            "the files `paja init` writes are already on {branch}, so there is nothing to change; \
             Paja is set up"
        );
    }
    git(
        work,
        &["commit", "-q", "-m", "Set this repository up for Paja"],
    )?;
    let debt = match &structure {
        Some(text) => Some(shape::check(work, text, base, "HEAD")?),
        None => None,
    };
    let mut push = vec!["push", "-q", "-u", "origin", BRANCH];
    // A bare lease compares against the local remote-tracking ref, which a fresh clone may lack; name
    // the value the remote has right now instead (no lease when the branch is not there).
    // A `paja/init` with no open pull request is left over from an earlier setup whose pull
    // request was closed or never opened: replaced like `--force` does, so nobody has to.
    let lease;
    if options.force || open_pull_request(ok, branch)?.is_none() {
        let refname = format!("refs/heads/{BRANCH}");
        let remote = git(work, &["ls-remote", "--heads", "origin", &refname])?;
        if let Some(sha) = remote.split_whitespace().next() {
            lease = format!("--force-with-lease={refname}:{sha}");
            push.push(&lease);
        }
    }
    git(work, &push).map_err(|err| {
        err.context(format!(
            "pushing {BRANCH} (never {branch}); check the `origin` remote, or run `paja init --force` if \
             {BRANCH} has an open pull request whose branch moved on"
        ))
    })?;
    let shapes: Vec<&shape::Shape> = stacks
        .iter()
        .filter_map(|s| table::shape_of(&s.file))
        .collect();
    let written: Vec<String> = files.iter().map(|(p, _)| format!("`{p}`")).collect();
    let body = format!(
        "Sets this repository up for Paja: {}.\n\nDetected: {}.{}{}\n\n\
         Paja starts working once this is merged: queue work by labelling an issue `{}`.",
        written.join(", "),
        if d.stacks.is_empty() {
            "no stack Paja knows; fill in `.paja/checks`".to_string()
        } else {
            d.stacks.join(", ")
        },
        review_section(&d),
        shape::summary(debt, &shapes),
        labels.work
    );
    let created = crate::forge::gh(
        ok,
        &[
            "pr",
            "create",
            "--base",
            branch,
            "--head",
            BRANCH,
            "--title",
            "Set this repository up for Paja",
            "--body",
            &body,
        ],
    );
    let out = match created {
        Ok(out) => out,
        Err(err) => {
            // The branch is already pushed: an open pull request from it is the one to report.
            match open_pull_request(ok, branch).ok().flatten() {
                Some(url) => url,
                None => {
                    return Err(err.context(format!(
                        "{BRANCH} is pushed but its pull request could not be opened; open one from \
                         {BRANCH} into {branch} by hand, or fix the error and run `paja init --force`"
                    )))
                }
            }
        }
    };
    let mut notes = Vec::new();
    if d.checks.is_empty() {
        notes.push(format!(
            "Paja found no checks it knows: fill in {CHECKS_FILE} (and {COMMANDS_FILE}) in the pull request"
        ));
    }
    if let Some(why) = &d.fallback {
        notes.push(why.clone());
    }
    let note = (!notes.is_empty()).then(|| notes.join("; "));
    Ok(Report {
        repo: top.display().to_string(),
        default_branch: branch.to_string(),
        branch: BRANCH.to_string(),
        detected: d,
        files: files.iter().map(|(p, _)| p.to_string()).collect(),
        ci: ci.to_string(),
        labels_created,
        pull_request: out.lines().last().unwrap_or_default().trim().to_string(),
        structure: debt,
        note,
    })
}
