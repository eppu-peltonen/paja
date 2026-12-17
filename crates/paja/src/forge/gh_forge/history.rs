//! A pull request's check history as [`super::GhForge`] asks GitHub for it: one GraphQL query
//! for the checks on the pull request's commits and on the pull request last merged into the
//! default branch, and how its answer is read.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use serde::Deserialize;

use super::GhForge;
use crate::forge::{issue_number, CheckHistory};

/// The pull request's last 100 commits, and the default branch's last 20 commits with the pull
/// requests each is associated with, every commit with its checks: check runs and commit
/// statuses both, as `gh pr checks` shows them.
const QUERY: &str = "query($owner: String!, $repo: String!, $number: Int!) { \
     repository(owner: $owner, name: $repo) { \
     pullRequest(number: $number) { commits(last: 100) { nodes { commit { ...checks } } } } \
     defaultBranchRef { target { ... on Commit { history(first: 20) { nodes { oid \
     associatedPullRequests(first: 5) { nodes { mergeCommit { oid } \
     commits(last: 1) { nodes { commit { ...checks } } } } } } } } } } } } \
     fragment checks on Commit { statusCheckRollup { contexts(first: 100) { nodes { \
     __typename ... on CheckRun { name status } ... on StatusContext { context state } } } } }";

impl GhForge<'_> {
    /// [`crate::forge::Forge::check_history`] through `gh api graphql`.
    pub(super) fn read_check_history(&self, pr: &str) -> Result<CheckHistory> {
        let number = issue_number(pr)
            .with_context(|| format!("{pr} names no pull request number; check its URL"))?;
        let out = self.run(&[
            "api",
            "graphql",
            "-F",
            "owner={owner}",
            "-F",
            "repo={repo}",
            "-F",
            &format!("number={number}"),
            "-f",
            &format!("query={QUERY}"),
        ])?;
        parse(&out).with_context(|| {
            format!(
                "`gh api graphql` printed no check history for {pr}; check `gh auth status` and \
                 that the pull request exists"
            )
        })
    }
}

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    repository: Repository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    pull_request: Option<PullRequest>,
    default_branch_ref: Option<BranchRef>,
}

#[derive(Deserialize)]
struct PullRequest {
    commits: Nodes<CommitNode>,
}

#[derive(Deserialize)]
struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct CommitNode {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    contexts: Nodes<Check>,
}

/// One check on a commit: a check run, or a commit status.
#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Check {
    #[serde(rename = "CheckRun")]
    Run { name: String, status: String },
    #[serde(rename = "StatusContext")]
    Status { context: String, state: String },
    #[serde(other)]
    Other,
}

impl Check {
    /// Its name, and whether it has finished, however it ended.
    fn read(&self) -> Option<(&str, bool)> {
        match self {
            Check::Run { name, status } => Some((name, status == "COMPLETED")),
            Check::Status { context, state } => {
                Some((context, !matches!(state.as_str(), "PENDING" | "EXPECTED")))
            }
            Check::Other => None,
        }
    }
}

impl Commit {
    fn checks(&self) -> impl Iterator<Item = (&str, bool)> {
        self.status_check_rollup
            .iter()
            .flat_map(|rollup| &rollup.contexts.nodes)
            .filter_map(Check::read)
    }

    fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.checks().map(|(name, _)| name.to_string())
    }
}

#[derive(Deserialize)]
struct BranchRef {
    target: Target,
}

#[derive(Deserialize)]
struct Target {
    history: Option<Nodes<MainCommit>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MainCommit {
    oid: String,
    associated_pull_requests: Nodes<Merged>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Merged {
    merge_commit: Option<Oid>,
    commits: Nodes<CommitNode>,
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
}

/// The check history in what the query printed; None when it is not the query's answer or names
/// no pull request.
fn parse(out: &str) -> Option<CheckHistory> {
    let repository = serde_json::from_str::<Answer>(out).ok()?.data.repository;
    let commits = repository.pull_request?.commits.nodes;
    let (head, earlier) = commits.split_last()?;
    // The newest commit on the default branch that a pull request was merged as.
    let last_merged = repository
        .default_branch_ref
        .and_then(|branch| branch.target.history)
        .into_iter()
        .flat_map(|history| history.nodes)
        .find_map(|on_main| {
            let oid = on_main.oid;
            on_main
                .associated_pull_requests
                .nodes
                .into_iter()
                .find(|pull| pull.merge_commit.as_ref().is_some_and(|m| m.oid == oid))
        });
    Some(CheckHistory {
        earlier: earlier.iter().flat_map(|c| c.commit.names()).collect(),
        last_merged: last_merged
            .iter()
            .flat_map(|pull| pull.commits.nodes.last())
            .flat_map(|c| c.commit.names())
            .collect(),
        finished: head
            .commit
            .checks()
            .filter(|(_, finished)| *finished)
            .map(|(name, _)| name.to_string())
            .collect::<BTreeSet<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    fn set(names: &[&str]) -> std::collections::BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_history_is_read_from_the_pull_request_s_commits_and_the_last_merge() {
        let run = |name: &str, status: &str| {
            format!(r#"{{"__typename": "CheckRun", "name": "{name}", "status": "{status}"}}"#)
        };
        let commit = |checks: &[String]| {
            format!(
                r#"{{"commit": {{"statusCheckRollup": {{"contexts": {{"nodes": [{}]}}}}}}}}"#,
                checks.join(", ")
            )
        };
        let status =
            r#"{"__typename": "StatusContext", "context": "ci/legacy", "state": "PENDING"}"#;
        let earlier = commit(&[run("checks", "COMPLETED"), run("unity", "COMPLETED")]);
        let head = commit(&[
            run("checks", "COMPLETED"),
            run("lint", "IN_PROGRESS"),
            status.to_string(),
        ]);
        let merged = commit(&[run("deploy-preview", "COMPLETED")]);
        let out = format!(
            r#"{{"data": {{"repository": {{
                "pullRequest": {{"commits": {{"nodes": [{earlier}, {{"commit": {{"statusCheckRollup": null}}}}, {head}]}}}},
                "defaultBranchRef": {{"target": {{"history": {{"nodes": [
                    {{"oid": "direct", "associatedPullRequests": {{"nodes": []}}}},
                    {{"oid": "m2", "associatedPullRequests": {{"nodes": [
                        {{"mergeCommit": {{"oid": "other"}}, "commits": {{"nodes": []}}}},
                        {{"mergeCommit": {{"oid": "m2"}}, "commits": {{"nodes": [{earlier}, {merged}]}}}}]}}}},
                    {{"oid": "m1", "associatedPullRequests": {{"nodes": [
                        {{"mergeCommit": {{"oid": "m1"}}, "commits": {{"nodes": [{earlier}]}}}}]}}}}
                ]}}}}}}
            }}}}}}"#
        );
        let history = parse(&out).unwrap();
        assert_eq!(history.earlier, set(&["checks", "unity"]));
        // Only the last commit of the newest pull request merged as a commit on the branch.
        assert_eq!(history.last_merged, set(&["deploy-preview"]));
        // A check still going, or a status still pending, has not finished.
        assert_eq!(history.finished, set(&["checks"]));
    }

    #[test]
    fn an_answer_without_the_pull_request_is_no_history() {
        assert!(parse("").is_none());
        assert!(parse(r#"{"data": {"repository": {"pullRequest": null}}}"#).is_none());
        let empty = r#"{"data": {"repository": {"pullRequest": {"commits": {"nodes": []}}}}}"#;
        assert!(parse(empty).is_none());
        // A repository whose default branch has no commit yet has no last merge.
        let first = r#"{"data": {"repository": {"pullRequest": {"commits": {"nodes": [
            {"commit": {"statusCheckRollup": null}}]}}, "defaultBranchRef": null}}}"#;
        assert_eq!(parse(first), Some(Default::default()));
    }
}
