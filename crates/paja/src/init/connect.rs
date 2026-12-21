//! `paja init --connect`: connect a local project to the GitHub repository the person created for
//! it. Sets `origin` to that repository, pushes the current branch as its first commits, and
//! creates the queue's labels there, the GitHub side `paja init --new` leaves to this step.
//!
//! Paja never creates the repository: the person does, empty (no README, licence or
//! `.gitignore`), so the project's first commit becomes its default branch. Running it again
//! after a failure, or after more commits, goes on where it stopped: an `origin` already at the
//! repository is kept and a branch already pushed is left. Only an empty repository is pushed
//! to: commits made after it was connected go through a pull request or the person's own push,
//! never this command.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::first_issues::{file_plan, FiledIssue};
use super::{create_labels, git, git_succeeds, with_next_steps};
use crate::ahjo;
use crate::forge::{Forge, FoundRepository, GhForge};
use crate::home::Home;
use crate::jono::{Labels, LABELS_FILE};

/// What `paja init --connect` did.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectReport {
    /// `owner/name`.
    pub repo: String,
    pub url: String,
    /// The project's folder, an absolute path.
    pub directory: String,
    /// The branch pushed, now the repository's default branch when it was empty.
    pub default_branch: String,
    /// Whether this run pushed it; false when the repository already had it.
    pub pushed: bool,
    /// The branch has commits newer than GitHub's, which connect leaves: they go through a pull
    /// request or the person's own push.
    pub unpushed: bool,
    /// The labels created; one the repository already had is not listed.
    pub labels_created: Vec<String>,
    /// The first milestone's issues, for a project `paja project make` made: every one, in build
    /// order, those an earlier connect filed included. Empty for any other project.
    pub issues: Vec<FiledIssue>,
    /// The work issue that records the first milestone's numbers in `docs/plan.md`, for a
    /// project `paja project make` made; null for any other.
    pub plan_update: Option<FiledIssue>,
    pub next_steps: Vec<String>,
}

impl ConnectReport {
    /// What `paja init --connect` prints without `--json`.
    pub fn text(&self) -> String {
        let labels = match self.labels_created.as_slice() {
            [] => "none (they were there)".to_string(),
            created => created.join(", "),
        };
        let pushed = if self.pushed {
            "pushed"
        } else {
            "already pushed"
        };
        let mut text = format!(
            "connected {} to {} ({})\n{pushed} {}\nlabels created: {labels}",
            self.directory, self.repo, self.url, self.default_branch
        );
        if !self.issues.is_empty() {
            text.push_str("\nthe plan's issues:");
            for issue in &self.issues {
                text.push_str(&format!(
                    "\n  #{} {} ({})",
                    issue.number, issue.title, issue.url
                ));
            }
        }
        if let Some(update) = &self.plan_update {
            text.push_str(&format!(
                "\nand #{} {} ({})",
                update.number, update.title, update.url
            ));
        }
        with_next_steps(text, &self.next_steps)
    }
}

/// What to do with the local branch, from what the repository on GitHub holds.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// The repository has nothing yet: push the first commits.
    Push,
    /// The repository's branch is at the local commit: a run before this one pushed it.
    AlreadyThere,
    /// The repository's branch is in the local history, with newer commits on top: a run
    /// before this one pushed it, and the newer commits are not this command's to push.
    Behind,
}

/// What GitHub holds for the project's branch, as connect found it.
#[derive(Debug, Clone, Copy)]
struct OnGitHub<'a> {
    /// The repository has no commit.
    empty: bool,
    /// The commit its branch of the project's name is at, if it has one.
    tip: Option<&'a str>,
    /// That commit is in the local history.
    behind: bool,
    /// The project's `origin` already points at the repository: a run before this one set it.
    connected: bool,
}

/// Decide the push of `branch`, at the local `head`, from what `github` holds for `repo`; an
/// error says why Paja won't push.
fn plan_push(repo: &str, branch: &str, head: &str, github: OnGitHub) -> Result<Plan> {
    match github.tip {
        Some(tip) if tip == head => Ok(Plan::AlreadyThere),
        Some(_) if github.behind => Ok(Plan::Behind),
        None if github.empty => Ok(Plan::Push),
        // Connected before: GitHub moved on, or this is another branch.
        _ if github.connected => bail!(
            "{repo} on GitHub has commits your `{branch}` lacks, or no `{branch}`; the project is \
             already connected: `git pull`, or check out the branch you connected, then run it \
             again"
        ),
        Some(_) => bail!(
            "{repo} on GitHub already has a different `{branch}`; Paja connects a project only to \
             an empty repository: create a new one with no README, licence or .gitignore, or \
             merge its `{branch}` into yours by hand and push"
        ),
        None => bail!(
            "{repo} on GitHub is not empty; Paja connects a project only to an empty repository: \
             create a new one with no README, licence or .gitignore"
        ),
    }
}

/// `owner/name`, lowercase, from a GitHub remote URL (`https://…/owner/name(.git)` or
/// `git@host:owner/name(.git)`); None when it names no repository.
fn named_repo(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    let mut parts = trimmed.rsplit(['/', ':']);
    let name = parts.next().filter(|n| !n.is_empty())?;
    let owner = parts.next().filter(|o| !o.is_empty())?;
    Some(format!("{owner}/{name}").to_ascii_lowercase())
}

/// Whether the person typed a URL rather than `owner/name`.
fn is_url(target: &str) -> bool {
    target.contains("://") || target.starts_with("git@")
}

/// Refuse a typed URL that isn't `repo`'s own (`owner/name`), which `origin` would get as typed.
fn check_typed(target: &str, repo: &str) -> Result<()> {
    if is_url(target) && named_repo(target) != Some(repo.to_ascii_lowercase()) {
        bail!("{target} is not the URL of {repo}; give the repository's own URL, or `{repo}`");
    }
    Ok(())
}

/// The URL a new `origin` gets: a URL as the person typed it, else the one `gh` clones with
/// (over SSH when it `prefers_ssh`).
fn origin_url(target: &str, remote: &FoundRepository, prefers_ssh: bool) -> String {
    if is_url(target) {
        target.to_string()
    } else if prefers_ssh {
        remote.ssh_url.clone()
    } else {
        format!("{}.git", remote.url.trim_end_matches('/'))
    }
}

/// The URL of `dir`'s `origin` when it points at `repo` (`owner/name`) on GitHub, as `forge`
/// sees the checkout, None when it has no `origin`; an `origin` anywhere else (another
/// repository, or the same name on another host) is refused.
fn origin_at(dir: &Path, repo: &str, forge: &GhForge) -> Result<Option<String>> {
    let Ok(current) = git(dir, &["remote", "get-url", "origin"]) else {
        return Ok(None);
    };
    let same = named_repo(&current) == Some(repo.to_ascii_lowercase())
        && forge
            .repo_name()
            .is_ok_and(|seen| seen.eq_ignore_ascii_case(repo));
    if !same {
        bail!(
            "{} already has the remote `origin` at {current}, not {repo} on GitHub; to connect it \
             to {repo} instead, run `git remote remove origin` there first",
            dir.display()
        );
    }
    Ok(Some(current))
}

/// The labels the project names in its committed `.paja/labels` (the defaults when it has none).
fn project_labels(dir: &Path) -> Result<Labels> {
    let spec = format!("HEAD:{LABELS_FILE}");
    let text = if git_succeeds(dir, &["cat-file", "-e", &spec]) {
        git(dir, &["show", &spec])?
    } else {
        String::new()
    };
    Labels::parse(&text)
}

/// A local project: its folder, as a native path, and the branch and commit it is at.
struct Project {
    dir: PathBuf,
    branch: String,
    head: String,
}

/// The project of the checkout at `path`.
fn project(path: &Path) -> Result<Project> {
    let top = git(path, &["rev-parse", "--show-toplevel"])?;
    let dir: PathBuf = Path::new(&top).components().collect();
    let branch = git(&dir, &["symbolic-ref", "--short", "HEAD"]).with_context(|| {
        format!(
            "{} is not on a branch; check one out, then connect it",
            dir.display()
        )
    })?;
    let head = git(&dir, &["rev-parse", "--verify", "-q", "HEAD"]).with_context(|| {
        format!(
            "`{branch}` has no commit yet in {}; commit first",
            dir.display()
        )
    })?;
    Ok(Project { dir, branch, head })
}

/// What to do after connecting the project in `dir`, whose work label is `work`; `behind` when
/// it has commits newer than GitHub's branch, `planned` when its plan's issues are filed.
fn next_steps(dir: &Path, work: &str, branch: &str, behind: bool, planned: bool) -> Vec<String> {
    let mut steps = Vec::new();
    if behind {
        steps.push(format!(
            "{branch} has commits newer than GitHub's; push them yourself (`git push`) or \
             through a pull request: Paja pushes only a project's first commits"
        ));
    }
    if !planned {
        steps.push(format!(
            "file an issue with /paja:spec in {} (it gets the `{work}` label)",
            dir.display()
        ));
    }
    steps.push("run `paja run --once`".into());
    steps
}

/// The commit `branch` is at in the repository git reaches as `source`, if it has the branch.
fn remote_tip(dir: &Path, source: &str, branch: &str) -> Result<Option<String>> {
    let found =
        git(dir, &["ls-remote", source, &format!("refs/heads/{branch}")]).with_context(|| {
            format!(
                "reading the branches at {source}; check that git can reach it (`gh auth \
                 setup-git` for HTTPS, or your SSH key), then run `paja init --connect` again"
            )
        })?;
    Ok(found.split_whitespace().next().map(str::to_string))
}

/// Connect the local project at `path` to the GitHub repository `target` (`owner/name` or its
/// URL): set `origin`, push the current branch and create the labels.
pub fn run_connect(home: &Home, path: &Path, target: &str) -> Result<ConnectReport> {
    let target = target.trim();
    if target.is_empty() || target.starts_with('-') {
        bail!(
            "--connect needs the GitHub repository, as `owner/name` or its URL, for example \
             `paja init --connect acme/my-app`"
        );
    }
    if !git_succeeds(path, &["rev-parse", "--git-dir"]) {
        bail!(
            "{} is not in a git repository; run it in the project's folder, or make one with \
             `paja init --new`",
            path.display()
        );
    }
    let ok = ahjo::untampered(home, path)?;
    let Project { dir, branch, head } = project(path)?;
    let forge = GhForge::new(home, &ok);

    crate::mestari::progress(&format!("init: finding {target} on GitHub"));
    let remote = forge.find_repository(target)?;
    let repo = remote.name_with_owner.clone();
    check_typed(target, &repo)?;
    let existing = origin_at(&dir, &repo, &forge)?;
    let url = existing
        .clone()
        .unwrap_or_else(|| origin_url(target, &remote, forge.prefers_ssh()));
    let source = if existing.is_some() { "origin" } else { &url };
    let tip = remote_tip(&dir, source, &branch)?;
    let behind = tip
        .as_deref()
        .is_some_and(|tip| git_succeeds(&dir, &["merge-base", "--is-ancestor", tip, &head]));
    let github = OnGitHub {
        empty: remote.is_empty,
        tip: tip.as_deref(),
        behind,
        connected: existing.is_some(),
    };
    let plan = plan_push(&repo, &branch, &head, github)?;

    if existing.is_none() {
        git(&dir, &["remote", "add", "--", "origin", &url])?;
    }
    let pushed = plan == Plan::Push;
    if pushed {
        crate::mestari::progress(&format!("init: pushing {branch} to {repo}"));
        git(&dir, &["push", "-q", "-u", "origin", &branch]).with_context(|| {
            format!(
                "pushing {branch} to {url}; check that git can push there (`gh auth setup-git` \
                 for HTTPS, or your SSH key), then run `paja init --connect {target}` again"
            )
        })?;
    }

    crate::mestari::progress("init: creating the work labels");
    let labels = project_labels(&dir)?;
    let labels_created = create_labels(&forge, Some(&repo), &labels)?;
    let first = file_plan(home, &forge, &dir, &repo, &labels.work)?;
    let (issues, plan_update) = (first.issues, first.plan_update);
    let next_steps = next_steps(
        &dir,
        &labels.work,
        &branch,
        plan == Plan::Behind,
        !issues.is_empty(),
    );

    Ok(ConnectReport {
        url: remote.url,
        default_branch: branch.clone(),
        directory: dir.display().to_string(),
        pushed,
        labels_created,
        issues,
        plan_update,
        unpushed: plan == Plan::Behind,
        next_steps,
        repo,
    })
}

#[cfg(test)]
mod tests {
    use super::{check_typed, named_repo, origin_url, plan_push, OnGitHub, Plan};
    use crate::forge::FoundRepository;

    #[test]
    fn origin_is_the_typed_url_else_the_one_gh_clones_with() {
        let found = FoundRepository {
            name_with_owner: "acme/app".into(),
            url: "https://github.com/acme/app".into(),
            ssh_url: "git@github.com:acme/app.git".into(),
            is_empty: true,
        };
        assert_eq!(
            origin_url("acme/app", &found, false),
            "https://github.com/acme/app.git"
        );
        assert_eq!(
            origin_url("acme/app", &found, true),
            "git@github.com:acme/app.git"
        );
        let typed = "ssh://git@github.com/acme/app";
        assert_eq!(origin_url(typed, &found, false), typed);
    }

    #[test]
    fn a_remote_url_names_its_repository_whatever_its_form() {
        for url in [
            "https://github.com/Acme/App.git",
            "https://github.com/acme/app/",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app",
        ] {
            assert_eq!(named_repo(url).as_deref(), Some("acme/app"), "{url}");
        }
        assert_eq!(named_repo("app"), None);
    }

    #[test]
    fn a_typed_url_must_name_the_repository_github_found() {
        assert!(check_typed("acme/app", "acme/app").is_ok());
        assert!(check_typed("git@github.com:Acme/app.git", "acme/app").is_ok());
        let error = check_typed("https://github.com/else/thing", "acme/app").unwrap_err();
        assert!(
            error.to_string().contains("not the URL of acme/app"),
            "{error}"
        );
    }

    #[test]
    fn only_an_empty_repository_or_its_own_branch_is_pushed_to() {
        let github = |empty, tip, behind, connected| OnGitHub {
            empty,
            tip,
            behind,
            connected,
        };
        let plan = |on| plan_push("acme/app", "main", "abc", on);
        assert_eq!(plan(github(true, None, false, false)).unwrap(), Plan::Push);
        // A run before this one pushed it.
        let there = plan(github(false, Some("abc"), false, true)).unwrap();
        assert_eq!(there, Plan::AlreadyThere);
        // More commits since a run pushed: the branch on GitHub is in their history.
        let behind = plan(github(false, Some("def"), true, true)).unwrap();
        assert_eq!(behind, Plan::Behind);
        // A repository made with a README has commits of its own.
        let error = plan(github(false, None, false, false))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("not empty") && error.contains("no README"),
            "{error}"
        );
        let error = plan(github(false, Some("def"), false, false))
            .unwrap_err()
            .to_string();
        assert!(error.contains("different `main`"), "{error}");
        // Connected before, and GitHub moved on: pull, don't make a new repository.
        let error = plan(github(false, Some("def"), false, true))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("already connected") && error.contains("git pull"),
            "{error}"
        );
        assert!(!error.contains("create a new one"), "{error}");
    }
}
