//! `paja init`: set an existing repository up for Paja in one pull request.
//!
//! An agent on the `init` role reads the default branch and proposes the stacks, checks, commands,
//! CI setup, high-risk paths, toolchains and services, whatever the languages; Paja keeps only what
//! the files on the default branch back up (see `detect`). The built-in table of known files (Rust,
//! Node, Python, Go) is the fallback when `--no-agent` is given or the agent can't run. From that
//! it proposes `.paja/checks`, `.paja/commands`, `.paja/models`, `.paja/high-risk` and
//! `.paja/protected` (the files that configure the checks, which agents never write), adds a
//! `CLAUDE.md` (or a "Working with Paja" section to the repository's own), maybe a CI workflow,
//! creates the work label, and opens a pull request from the branch `paja/init`. The files are
//! written in a temporary worktree of the default branch, so the person's checkout is never
//! touched, and nothing is pushed to the default branch.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::ahjo::{self, git_command};
use crate::home::Home;
use crate::jono::{Labels, LABELS_FILE};

use crate::structure::STRUCTURE_FILE;

mod claude;
mod connect;
mod detect;
mod files;
mod generate;
mod pull_request;
mod recommend;
mod scaffold;
mod shape;
mod start;
mod table;
use claude::{new_claude_file, CLAUDE_FILE};
pub use connect::{run_connect, ConnectReport};
pub use detect::{Check, Dropped, Environment, Service, Source, StackDir, Toolchain};
use files::{checks_file, commands_file, high_risk_file, protected_file};
pub use generate::check_stacks;
use pull_request::prepare_and_open;
pub use recommend::{
    choose_stack, recommend, skeleton_of, split_preferences, Recommendation, Recommendations,
};
pub use scaffold::{check_name, check_target, run_new, NewOptions, NewReport, STACKS};
pub use shape::Debt;
pub use start::before_run;
use table::{detect_stacks, Stack};

// The branch the pull request comes from (Mestari's init agent works on it too).
use crate::mestari::INIT_BRANCH as BRANCH;

const CHECKS_FILE: &str = ".paja/checks";
const COMMANDS_FILE: &str = ".paja/commands";
const MODELS_FILE: &str = ".paja/models";
const HIGH_RISK_FILE: &str = ".paja/high-risk";
const CI_FILE: &str = ".paja/ci";
const WORKFLOW_FILE: &str = ".github/workflows/paja.yml";

const MODELS: &str = "\
# The model, and optionally the effort, each agent role runs on: `role model [effort]`.
# Mestari reads this file from main, never from the branch under review.
# Roles: build (first build round), fix (later build rounds), review (first full review),
# re-review (normal-risk fix-only review), review-2 (second high-risk reviewer), triage
# (`paja triage`), plan (the pool's planner), init (`paja init`'s detection of the project),
# arbiter (settles an escalation before it reaches the person), spec (`paja work draft`) and
# survey (`paja survey`).
# A `fallback <model>` line names a model to use when the chosen one is busy.
# A role with no line runs on the account's default model.
build opus
fix opus
review opus
re-review sonnet
review-2 opus
triage sonnet
plan opus
arbiter opus
spec opus
survey opus
# The most turns one session of a role may take: `max-turns <role> <turns>`.
max-turns build 80
max-turns fix 80
max-turns review 30
max-turns re-review 30
max-turns review-2 30
";

/// What `paja init` can change.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Write a GitHub Actions workflow that runs the checks, when the repository has none.
    pub ci: bool,
    /// Run although `.paja/checks` is on the default branch: add the files, and the parts of the
    /// `CLAUDE.md` section, missing there, and leave the rest alone.
    pub force: bool,
    /// Don't run the detection agent: use the built-in table of known files.
    pub no_agent: bool,
}

/// What was found in the repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detected {
    /// The stacks, such as `rust` or `node (pnpm)`. Empty when none is known.
    pub stacks: Vec<String>,
    /// The commands proposed for `.paja/checks`, each with where it came from.
    pub checks: Vec<Check>,
    /// The programs proposed for `.paja/commands`.
    pub commands: Vec<String>,
    /// Where each stack lives, and the toolchains and services the checks need.
    pub environment: Environment,
    /// What the agent proposed that Paja could not back up, and why.
    pub dropped: Vec<Dropped>,
    /// Why the built-in table was used instead of the agent, when it was because the agent could
    /// not run or answered badly (not when `--no-agent` was given).
    pub fallback: Option<String>,
}

/// What `paja init` did.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub repo: String,
    pub default_branch: String,
    pub branch: String,
    pub detected: Detected,
    /// The files the pull request adds or changes, relative to the repository.
    pub files: Vec<String>,
    /// How the repository is set up for CI, not what this run wrote (`files` says that; with
    /// `--force` a file already on the default branch is left out): `workflow` (a workflow that
    /// runs the checks), `existing` (the repository has workflows) or `none` (`.paja/ci`).
    pub ci: String,
    /// The labels created; one the repository already had is not listed.
    pub labels_created: Vec<String>,
    pub pull_request: String,
    /// What is already over the `.paja/structure` rules written; null when the default branch
    /// had the file, which is left alone.
    pub structure: Option<Debt>,
    /// Said to the person when the checks need filling in.
    pub note: Option<String>,
}

/// The text of `.paja/structure` for `stacks`, each judged by its shape where it lives.
fn structure_file(stacks: &[Stack]) -> String {
    let shaped: Vec<(&str, &shape::Shape)> = stacks
        .iter()
        .filter_map(|s| Some((s.dir.as_str(), table::shape_of(&s.file)?)))
        .collect();
    shape::structure_file(&shaped)
}

fn detected(stacks: &[Stack]) -> Detected {
    let mut d = Detected::default();
    for stack in stacks {
        d.stacks.push(stack.name.clone());
        d.environment.stacks.push(StackDir {
            name: stack.name.clone(),
            dir: stack.dir.clone(),
            file: stack.file.clone(),
        });
        for check in &stack.checks {
            if !d.checks.iter().any(|c| c.command == check.command) {
                d.checks.push(check.clone());
            }
        }
        for command in &stack.commands {
            if !d.commands.contains(command) {
                d.commands.push(command.clone());
            }
        }
    }
    d
}

fn workflow_file(stacks: &[Stack], d: &Detected) -> String {
    let mut text = String::from(
        "name: Checks\n\non:\n  pull_request:\n\njobs:\n  checks:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n",
    );
    for stack in stacks {
        text.push_str(&stack.setup);
    }
    for check in &d.checks {
        text.push_str(&format!("      - run: {}\n", yaml_scalar(&check.command)));
    }
    text
}

/// A plain YAML scalar when it is safe, else a single-quoted one. A leading `~`, `-`, `?` or `,`
/// would be read as something else, and so would a word YAML reads as a bool or null, or a number.
fn yaml_scalar(text: &str) -> String {
    let reserved = ["true", "false", "yes", "no", "on", "off", "null", "y", "n"];
    if text.is_empty()
        || text.starts_with(['~', '-', '?', ',', ' '])
        || text.ends_with(' ')
        || reserved.contains(&text.to_ascii_lowercase().as_str())
        || text.replace('_', "").parse::<f64>().is_ok()
        || text.starts_with(['.', '0']) && text.len() > 1 && !text.contains(' ')
        || text.contains([
            ':', '#', '\'', '"', '{', '}', '[', ']', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
    {
        format!("'{}'", text.replace('\'', "''"))
    } else {
        text.to_string()
    }
}

/// Git in `dir`, trimmed stdout, or an error carrying git's stderr.
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("running git (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Create the `work` and `follow-up` labels in `repo` (`owner/name`; the checkout's own
/// repository when None); the ones created (one it already had is not listed).
fn create_labels(
    forge: &crate::forge::GhForge,
    repo: Option<&str>,
    labels: &Labels,
) -> Result<Vec<String>> {
    let mut created = Vec::new();
    for (label, description) in [
        (&labels.work, "Work for Paja"),
        (&labels.follow_up, "A non-blocking finding Paja filed"),
    ] {
        if forge.create_label(repo, label, description)? {
            created.push(label.clone());
        }
    }
    Ok(created)
}

/// `text`, then the `Next:` steps a report ends with, one per line.
fn with_next_steps(mut text: String, steps: &[String]) -> String {
    text.push_str("\n\nNext:\n");
    for step in steps {
        text.push_str(&format!("  {step}\n"));
    }
    text.trim_end().to_string()
}

fn git_succeeds(dir: &Path, args: &[&str]) -> bool {
    git_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The default branch's name and the revision to start from (`origin/<name>` when the checkout
/// has it, else the local branch).
fn default_branch(dir: &Path) -> Result<(String, String)> {
    let exists = |rev: &str| {
        git_succeeds(
            dir,
            &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
        )
    };
    let mut candidates = Vec::new();
    if let Ok(head) = git(
        dir,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) {
        if let Some(name) = head.strip_prefix("origin/") {
            candidates.push(name.to_string());
        }
    }
    candidates.extend(["main".to_string(), "master".to_string()]);
    for name in candidates {
        let remote = format!("origin/{name}");
        if exists(&remote) {
            return Ok((name, remote));
        }
        if exists(&name) {
            return Ok((name.clone(), name));
        }
    }
    bail!(
        "{} has no default branch `main` or `master` with a commit; make one commit on it, push it, \
         and run `paja init` again",
        dir.display()
    )
}

/// Set the repository at `repo` (any path inside its checkout) up for Paja.
pub fn run(home: &Home, repo: &Path, options: Options) -> Result<Report> {
    let ok = ahjo::untampered(home, repo)?;
    let top = PathBuf::from(git(repo, &["rev-parse", "--show-toplevel"])?);
    let (branch, base) = default_branch(&top)?;

    if !options.force {
        let mut revs = vec![base.clone()];
        revs.push(branch.clone());
        if revs
            .iter()
            .any(|rev| git_succeeds(&top, &["cat-file", "-e", &format!("{rev}:{CHECKS_FILE}")]))
        {
            bail!(
                "{CHECKS_FILE} is already on {branch} in {}, so Paja is set up; edit the files in \
                 `.paja/` there, or run `paja init --force` to add what is missing there (such as \
                 {STRUCTURE_FILE}) and take the rules an older `paja init` wrote out of CLAUDE.md, \
                 on the branch {BRANCH}",
                top.display()
            );
        }
    }

    let work = home.root().join(format!("init-{}", std::process::id()));
    if work.exists() {
        std::fs::remove_dir_all(&work).with_context(|| {
            format!(
                "removing {}; delete it by hand and run again",
                work.display()
            )
        })?;
    }
    git(
        &top,
        &[
            "worktree",
            "add",
            "--no-track",
            "-B",
            BRANCH,
            &work.display().to_string(),
            &base,
        ],
    )?;
    let outcome = prepare_and_open(home, &ok, &top, &work, &branch, &base, options);
    // The branch stays; only the scratch worktree goes.
    let removed = git(
        &top,
        &["worktree", "remove", "--force", &work.display().to_string()],
    );
    let report = outcome?;
    removed.with_context(|| {
        format!(
            "the pull request is open, but removing {} failed; run `git worktree prune` after deleting it",
            work.display()
        )
    })?;
    Ok(report)
}

/// What is at `path` on `base`, a file or a directory, if anything.
fn object_kind(top: &Path, base: &str, path: &str) -> Option<detect::Kind> {
    match git(top, &["cat-file", "-t", &format!("{base}:{path}")])
        .ok()?
        .as_str()
    {
        "blob" => Some(detect::Kind::File),
        "tree" => Some(detect::Kind::Dir),
        _ => None,
    }
}

/// The agent's proposal, validated against `base`. An error means the agent could not be used.
fn ask_agent(
    home: &Home,
    top: &Path,
    work: &Path,
    base: &str,
    branch: &str,
) -> Result<detect::Accepted> {
    crate::mestari::progress("init: asking the init agent to read the repository");
    let answer = crate::mestari::init_agent(
        home,
        top,
        work,
        base,
        branch,
        &detect::prompt(base),
        &detect::schema(),
    )?;
    let proposal = detect::Proposal::parse(answer)?;
    Ok(detect::validate(proposal, &|path| {
        object_kind(top, base, path)
    }))
}

/// One line of an error, short enough to show.
fn one_line(err: &anyhow::Error) -> String {
    let text = format!("{err:#}");
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > 300 {
        format!("{}…", line.chars().take(300).collect::<String>())
    } else {
        line.to_string()
    }
}

/// The stacks and what goes with them: the agent's, or the table's.
fn find_stacks(
    home: &Home,
    top: &Path,
    work: &Path,
    base: &str,
    branch: &str,
    options: Options,
) -> Result<(Vec<Stack>, Detected)> {
    if options.no_agent {
        let stacks = detect_stacks(work);
        let d = detected(&stacks);
        return Ok((stacks, d));
    }
    let asked = ask_agent(home, top, work, base, branch);
    // A run asked to stop (a first `stop now` lets the agent finish, a second ends it) writes
    // nothing to GitHub after the agent: `paja init` on its own counts no stop.
    if crate::platform::interrupts() > 0 {
        bail!(
            "stopped after the init agent, before Paja's setup wrote anything to GitHub; press \
             Start in Paja Desk (or run `paja run`) in {} again to set the repository up",
            top.display()
        );
    }
    let (accepted, why) = match asked {
        Ok(accepted) if !accepted.stacks.is_empty() => (accepted, None),
        Ok(accepted) => (
            accepted,
            Some(
                "the init agent proposed no stack that the files on the default branch back up"
                    .to_string(),
            ),
        ),
        Err(err) if crate::mestari::is_fatal(&err) => return Err(err),
        Err(err) => (
            detect::Accepted::default(),
            Some(format!(
                "the init agent could not be used ({})",
                one_line(&err)
            )),
        ),
    };
    let stacks: Vec<Stack> = if why.is_some() {
        detect_stacks(work)
    } else {
        accepted
            .stacks
            .iter()
            .map(|a| Stack {
                name: a.name.clone(),
                dir: a.dir.clone(),
                file: a.file.clone(),
                checks: a.checks.clone(),
                commands: a.commands.clone(),
                high_risk: a.high_risk.clone(),
                protected: a.protected.clone(),
                setup: detect::render_setup(&a.setup, &a.dir, &yaml_scalar),
            })
            .collect()
    };
    let mut d = detected(&stacks);
    // The agent's toolchains and services go with its stacks: on fallback the table's stacks
    // are used alone, so the environment isn't half the agent's.
    if why.is_none() {
        d.environment.toolchains = accepted.toolchains;
        d.environment.services = accepted.services;
    }
    d.dropped = accepted.dropped;
    d.fallback = why.map(|why| {
        format!(
            "{why}; the built-in table of known files (Rust, Node, Python, Go) was used instead"
        )
    });
    Ok((stacks, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_paja_init_writes_are_pajas_default_lineup() {
        let models = crate::mestari::Models::parse(MODELS).unwrap();
        let lineup: Vec<(&str, &str)> = models
            .roles
            .iter()
            .map(|(role, chosen)| {
                assert_eq!(chosen.effort, None, "{role} runs at default effort");
                (role.as_str(), chosen.model.as_str())
            })
            .collect();
        assert_eq!(
            lineup,
            [
                ("arbiter", "opus"),
                ("build", "opus"),
                ("fix", "opus"),
                ("plan", "opus"),
                ("re-review", "sonnet"),
                ("review", "opus"),
                ("review-2", "opus"),
                ("spec", "opus"),
                ("survey", "opus"),
                ("triage", "sonnet"),
            ]
        );
        assert!(models.skipped.is_empty(), "{:?}", models.skipped);
    }

    #[test]
    fn a_working_directory_yaml_would_misread_is_quoted() {
        let step = detect::Step {
            uses: String::new(),
            with: Vec::new(),
            run: "npm ci".to_string(),
        };
        let at = |dir: &str| detect::render_setup(std::slice::from_ref(&step), dir, &yaml_scalar);
        assert!(at("@scope/pkg").contains("working-directory: '@scope/pkg'\n"));
        assert!(at("apps/web").contains("working-directory: apps/web\n"));
        assert_eq!(yaml_scalar("~x"), "'~x'");
        assert_eq!(yaml_scalar("a~b"), "a~b");
        for misread in [
            "-x", "?x", ",x", "true", "Null", "off", "2024", "1.5", "", "1_000", "0x10", "0o7",
            ".inf",
        ] {
            assert_eq!(yaml_scalar(misread), format!("'{misread}'"), "{misread}");
        }
        assert_eq!(yaml_scalar("npm ci"), "npm ci");
    }

    #[test]
    fn node_checks_follow_the_scripts_and_the_lockfile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"test": "jest", "lint": "eslint ."}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        let d = detected(&detect_stacks(dir.path()));
        assert_eq!(d.stacks, ["node (pnpm)"]);
        let checks: Vec<&str> = d.checks.iter().map(|c| c.command.as_str()).collect();
        assert_eq!(checks, ["pnpm test", "pnpm run lint"]);
        assert!(d.checks.iter().all(|c| c.source == Source::Table));
        assert_eq!(d.commands, ["pnpm"]);
        assert_eq!(d.environment.stacks[0].dir, ".");
    }

    #[test]
    fn npms_placeholder_test_script_is_no_check() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"test": "echo \"Error: no test specified\" && exit 1"}}"#,
        )
        .unwrap();
        let d = detected(&detect_stacks(dir.path()));
        assert!(d.checks.is_empty(), "{d:?}");
        assert!(checks_file(&d).contains("Fill in"));
    }

    #[test]
    fn nothing_known_gives_commented_templates() {
        let dir = tempfile::tempdir().unwrap();
        let d = detected(&detect_stacks(dir.path()));
        assert_eq!(d, Detected::default());
        assert!(commands_file(&d).contains("# make"));
    }
}
