//! `paja init --connect`: connect a local project to the GitHub repository the person created for
//! it. Sets `origin` to that repository, pushes the current branch as its first commits, and
//! creates the queue's labels there, the GitHub side `paja init --new` leaves to this step.
//!
//! Paja never creates the repository: the person does, empty (no README, licence or
//! `.gitignore`), so the project's first commit becomes its default branch. Running it again
//! after a failure goes on where it stopped: an `origin` already at the repository and a branch
//! already pushed are kept.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{create_labels, git, git_succeeds};
use crate::ahjo;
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
    /// The labels created; one the repository already had is not listed.
    pub labels_created: Vec<String>,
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
            "connected {} to {} ({})\n{pushed} {}\nlabels created: {labels}\n\nNext:\n",
            self.directory, self.repo, self.url, self.default_branch
        );
        for step in &self.next_steps {
            text.push_str(&format!("  {step}\n"));
        }
        text.trim_end().to_string()
    }
}

/// The repository as `gh repo view` describes it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Remote {
    name_with_owner: String,
    url: String,
    ssh_url: String,
    is_empty: bool,
}

/// What to do with the local branch, from what the repository on GitHub holds.
#[derive(Debug, PartialEq, Eq)]
enum Push {
    /// The repository has nothing yet, or not this branch: push it.
    Push,
    /// The repository's branch is at the local commit: a run before this one pushed it.
    AlreadyThere,
}

/// Decide the push from whether the repository is empty, the commit its `branch` is at (if it
/// has one) and the local `head`; an error says why Paja won't push.
fn plan_push(repo: &str, branch: &str, empty: bool, tip: Option<&str>, head: &str) -> Result<Push> {
    match tip {
        Some(tip) if tip == head => Ok(Push::AlreadyThere),
        Some(_) => bail!(
            "{repo} on GitHub already has a different `{branch}`; Paja connects a project only to \
             an empty repository: create a new one with no README, licence or .gitignore, or \
             merge its `{branch}` into yours by hand and push"
        ),
        None if empty => Ok(Push::Push),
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

/// The URL `origin` gets: a URL as the person typed it, else the one `gh`'s `git_protocol` would
/// clone with.
fn origin_url(ok: &ahjo::Untampered, target: &str, remote: &Remote) -> String {
    if is_url(target) {
        return target.to_string();
    }
    let ssh =
        crate::forge::gh(ok, &["config", "get", "git_protocol"]).is_ok_and(|p| p.trim() == "ssh");
    if ssh {
        remote.ssh_url.clone()
    } else {
        format!("{}.git", remote.url.trim_end_matches('/'))
    }
}

/// The repository `target` names, as `gh` sees it.
fn view(ok: &ahjo::Untampered, target: &str) -> Result<Remote> {
    let out = crate::forge::gh(
        ok,
        &[
            "repo",
            "view",
            target,
            "--json",
            "nameWithOwner,url,sshUrl,isEmpty",
        ],
    )
    .with_context(|| {
        format!(
            "finding {target} on GitHub; create the repository there first (empty: no README, \
             licence or .gitignore), and check `gh auth status`"
        )
    })?;
    serde_json::from_str(&out).with_context(|| format!("reading `gh repo view {target}`: {out}"))
}

/// Whether `dir` needs `origin` added: false when it already points at `remote`; an `origin` at
/// another repository is refused.
fn needs_origin(dir: &Path, remote: &Remote) -> Result<bool> {
    let Ok(current) = git(dir, &["remote", "get-url", "origin"]) else {
        return Ok(true);
    };
    if named_repo(&current) != Some(remote.name_with_owner.to_ascii_lowercase()) {
        bail!(
            "{} already has the remote `origin` at {current}, not {}; to connect it to {} \
             instead, run `git remote remove origin` there first",
            dir.display(),
            remote.name_with_owner,
            remote.name_with_owner
        );
    }
    Ok(false)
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

/// Connect the local project at `path` to the GitHub repository `target` (`owner/name` or its
/// URL): set `origin`, push the current branch and create the labels.
pub fn run_connect(home: &Home, path: &Path, target: &str) -> Result<ConnectReport> {
    let target = target.trim();
    if target.is_empty() {
        bail!(
            "--connect needs the GitHub repository, as `owner/name` or its URL, for example \
             `paja init --connect acme/my-app`"
        );
    }
    let dir = git(path, &["rev-parse", "--show-toplevel"])
        .map(std::path::PathBuf::from)
        .with_context(|| {
            format!(
                "{} is not in a git repository; run it in the project's folder, or make one with \
                 `paja init --new`",
                path.display()
            )
        })?;
    let branch = git(&dir, &["symbolic-ref", "--short", "HEAD"])
        .context("the project is not on a branch; check one out, then connect it")?;
    let head = git(&dir, &["rev-parse", "--verify", "-q", "HEAD"]).with_context(|| {
        format!(
            "`{branch}` has no commit yet in {}; commit first",
            dir.display()
        )
    })?;
    let ok = ahjo::untampered(home, &dir)?;

    crate::mestari::progress(&format!("init: finding {target} on GitHub"));
    let remote = view(&ok, target)?;
    let repo = remote.name_with_owner.clone();
    let url = origin_url(&ok, target, &remote);
    let add_origin = needs_origin(&dir, &remote)?;
    let tip = git(&dir, &["ls-remote", &url, &format!("refs/heads/{branch}")])
        .with_context(|| format!("reading {repo}'s branches; check that git can reach {url}"))?;
    let tip = tip.split_whitespace().next();
    let plan = plan_push(&repo, &branch, remote.is_empty, tip, &head)?;

    if add_origin {
        git(&dir, &["remote", "add", "origin", &url])?;
    }
    let pushed = plan == Push::Push;
    if pushed {
        crate::mestari::progress(&format!("init: pushing {branch} to {repo}"));
        git(&dir, &["push", "-q", "-u", "origin", &branch])?;
    }

    crate::mestari::progress("init: creating the work labels");
    let labels = project_labels(&dir)?;
    let labels_created = create_labels(&ok, &labels)?;

    Ok(ConnectReport {
        url: remote.url,
        directory: dir.display().to_string(),
        default_branch: branch,
        pushed,
        labels_created,
        next_steps: vec![
            format!(
                "file an issue with /paja:spec in {} (it gets the `{}` label)",
                dir.display(),
                labels.work
            ),
            "run `paja run --once`".into(),
        ],
        repo,
    })
}

#[cfg(test)]
mod tests {
    use super::{named_repo, plan_push, Push};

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
    fn only_an_empty_repository_or_its_own_branch_is_pushed_to() {
        let plan = |empty, tip| plan_push("acme/app", "main", empty, tip, "abc");
        assert_eq!(plan(true, None).unwrap(), Push::Push);
        assert_eq!(plan(false, Some("abc")).unwrap(), Push::AlreadyThere);
        // A repository made with a README has commits of its own.
        let error = plan(false, None).unwrap_err().to_string();
        assert!(
            error.contains("not empty") && error.contains("no README"),
            "{error}"
        );
        let error = plan(false, Some("def")).unwrap_err().to_string();
        assert!(error.contains("different `main`"), "{error}");
    }
}
