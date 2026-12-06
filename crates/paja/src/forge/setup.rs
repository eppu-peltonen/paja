//! What setting a repository up asks GitHub, as typed values: the repository a person names, the
//! protocol `gh` clones with, and the queue's labels. `GhForge` alone knows the `gh` arguments,
//! the JSON and the error text behind them; `paja init` and `paja init --connect` take the values.

use anyhow::{Context, Result};
use serde::Deserialize;

use super::GhForge;

/// A repository on GitHub, found by the name or URL a person gave.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundRepository {
    /// `owner/name`.
    pub name_with_owner: String,
    /// Its web URL, `https://github.com/owner/name`.
    pub url: String,
    /// What `git` reaches it by over SSH.
    pub ssh_url: String,
    /// True while it has no commit.
    pub is_empty: bool,
}

/// An open pull request from a branch, as `gh pr list` describes it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedPull {
    url: String,
    /// From another repository's branch of the same name: a fork's.
    is_cross_repository: bool,
    base_ref_name: String,
}

impl GhForge<'_> {
    /// The URL of an open pull request from this repository's branch `head` (never a fork's of
    /// the same name), into `base` when given, else into any branch; an error when GitHub can't
    /// say.
    pub fn open_pull_request_from(&self, head: &str, base: Option<&str>) -> Result<Option<String>> {
        let out = self.gh(&[
            "pr",
            "list",
            "--head",
            head,
            "--state",
            "open",
            "--json",
            "url,isCrossRepository,baseRefName",
        ])?;
        let listed: Vec<ListedPull> = serde_json::from_str(out.trim()).with_context(|| {
            format!(
                "reading the open pull requests from {head} (`gh pr list` answered {:?}); check \
                 `gh auth status`",
                out.trim()
            )
        })?;
        Ok(listed
            .into_iter()
            .find(|pr| !pr.is_cross_repository && base.is_none_or(|b| pr.base_ref_name == b))
            .map(|pr| pr.url))
    }

    /// The repository `target` (`owner/name` or its URL) names; an error says to create it
    /// first.
    pub fn find_repository(&self, target: &str) -> Result<FoundRepository> {
        let out = self
            .gh(&[
                "repo",
                "view",
                target,
                "--json",
                "nameWithOwner,url,sshUrl,isEmpty",
            ])
            .with_context(|| {
                format!(
                    "finding {target} on GitHub; create the repository there first (empty: no \
                     README, licence or .gitignore), and check `gh auth status`"
                )
            })?;
        serde_json::from_str(&out)
            .with_context(|| format!("reading `gh repo view {target}`: {out}"))
    }

    /// Whether `gh` clones over SSH (its `git_protocol`) rather than HTTPS.
    pub fn prefers_ssh(&self) -> bool {
        self.gh(&["config", "get", "git_protocol"])
            .is_ok_and(|p| p.trim() == "ssh")
    }

    /// Create the label `name` in `repo` (`owner/name`; the checkout's own repository when
    /// None): true when created, false when the repository already had it.
    pub fn create_label(&self, repo: Option<&str>, name: &str, description: &str) -> Result<bool> {
        let mut args = vec!["label", "create", name, "--description", description];
        if let Some(repo) = repo {
            args.extend(["--repo", repo]);
        }
        match self.gh(&args) {
            Ok(_) => Ok(true),
            Err(err) if err.to_string().contains("already exists") => Ok(false),
            Err(err) => Err(err.context(format!("creating the label `{name}`"))),
        }
    }
}
