//! [`GhForge`]: the [`Forge`] behind the GitHub CLI, and the only code that knows `gh`'s
//! arguments, its JSON, its error texts and `PAJA_GH`. How it reads what `gh` prints is in
//! [`reads`].

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use super::{
    comment_id, BranchRead, CheckHistory, Checks, Forge, IssueState, MergeMethod, NewLabel,
    NewPullRequest, OpenIssue, Outside, RepoSettings, RulesUnreadable, TagRuleset, Thread,
    Unmergeable, Unmerged, TITLED_LIMIT,
};
use crate::ahjo::Untampered;
use crate::comment::body_file;
use crate::gh::{clip, program, tail};
use crate::home::Home;

mod history;
mod reads;

use reads::{
    checks_ended, cut_short, failed_job, is_repo_name, is_user_login, label_missing, last_table,
    merge_refusal, parse_open_issues, parse_settings, permits_writing, query_value, Ended,
};

/// The forge behind the GitHub CLI, run in a checkout the tamper check passed.
pub struct GhForge<'a> {
    ok: &'a Untampered,
    /// Where a body too long for a command line is written for `--body-file`.
    home: &'a Home,
    limit: Option<Duration>,
}

/// A body longer than this, or with a line break, goes to `gh` in a file: a long one would not
/// fit a Windows command line.
const INLINE_BODY_CHARS: usize = 1000;

/// GitHub's limit for a pull request's description, in characters.
const PR_BODY_CHARS: usize = 65_536;

/// The `gh pr merge` flag of each merge method.
const SQUASH: &str = "--squash";
const REBASE: &str = "--rebase";
const MERGE: &str = "--merge";

impl<'a> GhForge<'a> {
    /// `gh` in the checkout `ok`, writing long bodies under `home`.
    pub fn new(home: &'a Home, ok: &'a Untampered) -> Self {
        GhForge {
            ok,
            home,
            limit: None,
        }
    }

    /// The same forge, with each `gh` stopped once it has run for `limit`.
    pub fn within(self, limit: Option<Duration>) -> Self {
        GhForge { limit, ..self }
    }

    /// `gh args` in the checkout, within the limit; also how `rules.rs` asks for the rules.
    pub(super) fn gh(&self, args: &[&str]) -> Result<String> {
        gh_within(self.ok, args, self.limit)
    }

    /// `gh args`, its error naming the whole command and ending with what gh printed.
    fn run(&self, args: &[&str]) -> Result<String> {
        crate::gh::run_reporting_within(self.ok.path(), args, self.limit)
    }

    /// [`GhForge::run`] with `--body-file` and a file holding `body`, removed once gh is done.
    fn run_with_body_file(&self, args: &[&str], stem: &str, body: &str) -> Result<String> {
        let file = body_file(self.home, stem, body)?;
        let file_arg = file.to_string_lossy();
        let out = self.run(&[args, &["--body-file", &file_arg]].concat());
        let _ = std::fs::remove_file(&file);
        out
    }

    /// `gh` with `args`, then `--body <body>` or `--body-file <file>`.
    fn gh_with_body(&self, args: &[&str], stem: &str, body: &str) -> Result<String> {
        if body.len() <= INLINE_BODY_CHARS && !body.contains('\n') {
            return self.gh(&[args, &["--body", body]].concat());
        }
        let file = body_file(self.home, stem, body)?;
        let file_arg = file.to_string_lossy();
        let out = self.gh(&[args, &["--body-file", &file_arg]].concat());
        let _ = std::fs::remove_file(&file);
        out
    }

    fn edit(&self, number: u64, flag: &str, label: &str) -> Result<String> {
        self.gh(&["issue", "edit", &number.to_string(), flag, label])
    }

    /// Why GitHub won't let the signed-in `gh` account merge with `flag` in `repo`, asked after
    /// a merge failed: its permission there is below write, or the method is now off. None
    /// when GitHub shows neither, or `gh` can't say, so the failure is an error instead.
    fn merge_refused(&self, repo: &str, flag: &str) -> Option<String> {
        let out = self
            .run(&[
                "repo",
                "view",
                "--json",
                "viewerPermission,squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed",
            ])
            .ok()?;
        let v: Value = serde_json::from_str(&out).ok()?;
        merge_refusal(&v, repo, flag)
    }

    /// `gh pr merge` of `pr` with `method`, deleting its branch, with `extra` arguments; why
    /// it didn't merge, asked of GitHub when it refused.
    fn merge_with(
        &self,
        repo: &str,
        pr: &str,
        method: MergeMethod,
        extra: &[&str],
    ) -> Result<(), Unmerged> {
        let flag = match method {
            MergeMethod::Squash => SQUASH,
            MergeMethod::Rebase => REBASE,
            MergeMethod::Merge => MERGE,
        };
        let args = [&["pr", "merge", pr, flag, "--delete-branch"][..], extra].concat();
        let Err(err) = self.run(&args) else {
            return Ok(());
        };

        let text = format!("{err:#}").to_lowercase();
        // Whether GitHub refused it is asked of GitHub, not read from the error's wording.
        let why = if let Some(why) = self.merge_refused(repo, flag) {
            Unmergeable::Refused(why)
        } else if text.contains("conflict") || text.contains("not mergeable") {
            Unmergeable::Conflict
        } else if text.contains("status check") {
            Unmergeable::ChecksRequired
        } else {
            Unmergeable::Failed
        };
        let advice = match why {
            Unmergeable::Refused(_) | Unmergeable::Conflict => None,
            Unmergeable::ChecksRequired | Unmergeable::Failed => {
                let gh = program();
                Some(format!(
                    "{gh} pr merge {pr} failed; unless gh's message says why (a network error, a \
                     conflict), check that the token `{gh} auth status` shows may write to \
                     {repo}, and the default branch's protection rules"
                ))
            }
        };
        Err(Unmerged {
            why,
            error: err,
            advice,
        })
    }

    /// The last lines of the first failed job's log that `gh pr checks` linked to in `checks`,
    /// if `gh` can read it.
    fn failed_log(&self, checks: &str) -> Option<String> {
        const LINES: usize = 60;
        let job = failed_job(checks)?;
        let log = self
            .run(&["run", "view", "--job", &job, "--log-failed"])
            .ok()?;
        let lines: Vec<&str> = log.lines().collect();
        let tail = lines[lines.len().saturating_sub(LINES)..].join("\n");
        (!tail.trim().is_empty()).then_some(tail)
    }
}

impl Forge for GhForge<'_> {
    fn repo_name(&self) -> Result<String> {
        let out = self.gh(&["repo", "view", "--json", "nameWithOwner"])?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Repo {
            name_with_owner: String,
        }
        serde_json::from_str::<Repo>(&out)
            .ok()
            .map(|r| r.name_with_owner)
            .filter(|name| !name.is_empty())
            .with_context(|| {
                format!(
                    "`{} repo view` did not name the repository of {}; check `gh auth status` \
                     and that this checkout has a GitHub remote",
                    program(),
                    self.ok.path().display()
                )
            })
    }

    /// Asked of GitHub's REST API by the old name, which GitHub redirects to a renamed or moved
    /// repository.
    fn current_name(&self, repo: &str) -> Result<String> {
        if !is_repo_name(repo) {
            bail!("{repo:?} is not a repository name of the form owner/name");
        }
        let out = self.gh(&["api", &format!("repos/{repo}"), "--jq", ".full_name"])?;
        let name = out.trim();
        if !is_repo_name(name) {
            bail!(
                "`{} api repos/{repo}` named no repository; check `gh auth status`",
                program()
            );
        }
        Ok(name.to_string())
    }

    /// Read from the REST issues listing, not `gh issue list --label`: gh answers that from
    /// GitHub's search index, which can lag a label just added to an older issue.
    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>> {
        let path = format!(
            "repos/{{owner}}/{{repo}}/issues?state=open&labels={}&per_page=100",
            query_value(label)
        );
        let out = self.gh(&["api", &path, "--paginate"])?;
        parse_open_issues(&out, limit).with_context(|| {
            format!(
                "`{} api {path} --paginate` printed something that is not a list of issues; \
                 check `gh auth status`",
                program()
            )
        })
    }

    /// Found through GitHub's search, which matches words, then held to the exact prefix here.
    fn open_issues_titled(&self, prefix: &str) -> Result<Vec<OpenIssue>> {
        let search = format!(
            "in:title \"{}\" sort:created-desc",
            prefix.replace('"', "").trim()
        );
        let limit = TITLED_LIMIT.to_string();
        let out = self.gh(&[
            "issue",
            "list",
            "--state",
            "open",
            "--search",
            &search,
            "--json",
            "number,title,body,url,labels,author",
            "--limit",
            &limit,
        ])?;
        let issues: Vec<OpenIssue> = serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue list --search '{search}'` printed something that is not a list of \
                 issues; check `gh auth status`",
                program()
            )
        })?;
        Ok(issues
            .into_iter()
            .filter(|i| super::titled(&i.title, prefix))
            .collect())
    }

    fn thread(&self, number: u64) -> Result<Thread> {
        let out = self.gh(&[
            "issue",
            "view",
            &number.to_string(),
            "--json",
            "labels,comments",
        ])?;
        serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue view {number}` printed something that is not an issue's labels and \
                 comments; check `gh auth status`",
                program()
            )
        })
    }

    fn can_write(&self, login: &str) -> Option<bool> {
        if !is_user_login(login) {
            return Some(false);
        }
        let path = format!("repos/{{owner}}/{{repo}}/collaborators/{login}/permission");
        let out = crate::gh::output_within(
            self.ok.path(),
            &["api", &path, "--jq", ".permission"],
            self.limit,
        )
        .ok()?;
        out.status
            .success()
            .then(|| permits_writing(&String::from_utf8_lossy(&out.stdout)))
    }

    fn issue(&self, number: u64) -> Result<Outside> {
        let out = self.gh(&[
            "issue",
            "view",
            &number.to_string(),
            "--json",
            "number,title,body,author,url,state",
        ])?;
        let mut issue: Outside = serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue view {number}` printed something that is not an issue; check `gh \
                 auth status` and the issue number",
                program()
            )
        })?;
        if issue.number != number {
            bail!(
                "`{} issue view {number}` printed issue #{}; check the issue number",
                program(),
                issue.number
            );
        }
        // `gh issue view` shows a pull request too, under its `/pull/` URL.
        issue.pull_request = is_pull_url(&issue.url);
        Ok(issue)
    }

    fn state(&self, number: u64) -> Result<IssueState> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}");
        let output = crate::gh::output_within(
            self.ok.path(),
            &["api", &path, "--jq", ".state"],
            self.limit,
        )?;
        let state = String::from_utf8_lossy(&output.stdout)
            .trim()
            .to_ascii_lowercase();
        Ok(match (output.status.success(), state.as_str()) {
            (true, "closed") => IssueState::Closed,
            (true, "open") => IssueState::Open,
            _ => IssueState::Unreadable,
        })
    }

    fn reopened(&self, number: u64) -> Result<Vec<String>> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/events");
        let out = self.gh(&[
            "api",
            &path,
            "--paginate",
            "--jq",
            ".[] | select(.event == \"reopened\") | .created_at",
        ])?;
        Ok(out.lines().map(str::to_string).collect())
    }

    fn add_label(&self, number: u64, label: &NewLabel) -> Result<()> {
        match self.edit(number, "--add-label", label.name) {
            Ok(_) => Ok(()),
            // Only a label the repository lacks is created; any other failure (the network, a
            // deleted issue, no permission) is the error, not a reason to make a label.
            Err(err) if label_missing(&err, label.name) => {
                self.gh(&[
                    "label",
                    "create",
                    label.name,
                    "--color",
                    label.color,
                    "--description",
                    label.description,
                ])?;
                self.edit(number, "--add-label", label.name).map(drop)
            }
            Err(err) => Err(err),
        }
    }

    fn remove_label(&self, number: u64, label: &str) -> Result<()> {
        self.edit(number, "--remove-label", label).map(drop)
    }

    fn post_comment(&self, number: u64, body: &str) -> Result<Option<u64>> {
        let n = number.to_string();
        let out = self.gh_with_body(&["issue", "comment", &n], &format!("comment-{n}"), body)?;
        Ok(comment_id(out.lines().last().unwrap_or_default()))
    }

    fn edit_comment(&self, id: u64, body: &str) -> Result<()> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{id}");
        self.gh(&["api", "-X", "PATCH", &path, "-f", &format!("body={body}")])
            .map(drop)
    }

    fn delete_comment(&self, id: u64) -> Result<()> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{id}");
        self.gh(&["api", "-X", "DELETE", &path]).map(drop)
    }

    fn open_issue(&self, label: Option<&str>, title: &str, body: &str) -> Result<String> {
        let mut args = vec!["issue", "create"];
        if let Some(label) = label {
            args.extend(["--label", label]);
        }
        args.extend(["--title", title]);
        let url = self.gh_with_body(&args, "issue", body)?;
        Ok(url.lines().last().unwrap_or_default().trim().to_string())
    }

    fn settings(&self) -> Result<RepoSettings> {
        let out = self.run(&[
            "repo",
            "view",
            "--json",
            "defaultBranchRef,squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed",
        ])?;
        parse_settings(&out).with_context(|| {
            format!(
                "`{} repo view` gave no default branch: an empty repository has none until its \
                 first push, so push a first commit; otherwise check `gh auth status`",
                program()
            )
        })
    }

    fn has_workflow(&self) -> Result<bool> {
        Ok(!self.run(&["workflow", "list"])?.is_empty())
    }

    fn open_pull_request(&self, branch: &str) -> Result<Option<String>> {
        let url = self.run(&[
            "pr",
            "view",
            branch,
            "--json",
            "url,state",
            "--jq",
            "select(.state == \"OPEN\") | .url",
        ])?;
        Ok(Some(url).filter(|url| !url.is_empty()))
    }

    fn create_pull_request(&self, new: &NewPullRequest) -> Result<String> {
        let args = [
            "pr", "create", "--base", new.base, "--head", new.head, "--title", new.title,
        ];
        let body = cut_short(new.body.to_string(), PR_BODY_CHARS);
        self.run_with_body_file(&args, "pr", &body)
    }

    fn describe_pull_request(&self, pr: &str, body: &str) -> Result<()> {
        let body = cut_short(body.to_string(), PR_BODY_CHARS);
        self.run_with_body_file(&["pr", "edit", pr], "pr", &body)
            .map(drop)
    }

    /// One `gh pr checks --watch --fail-fast`, then how each check ended, read from `gh pr checks
    /// --json` rather than from the watch's text, which is clipped to its last 4000 bytes and
    /// can lose the failed row. `gh` exits 0 when none failed and none is pending, so a watch
    /// that ended well is [`Checks::Passed`] only when every check is in the `pass` or
    /// `skipping` bucket: one in `cancel` is [`Checks::Cancelled`], and one still pending, or
    /// checks that can't be read, an error.
    fn watch_checks(&self, pr: &str, until: Instant) -> Result<Checks> {
        let gh = program();
        let args = ["pr", "checks", pr, "--watch", "--fail-fast"];
        let mut cmd = crate::platform::command(&gh);
        cmd.env("GH_PROMPT_DISABLED", "1")
            .current_dir(self.ok.path())
            .args(args)
            .stdin(std::process::Stdio::null());
        let ended =
            crate::platform::output_until_stopped_or(&mut cmd, until).with_context(|| {
                format!("running `{gh}` (install the GitHub CLI and run `gh auth login`)")
            })?;
        if ended.timed_out {
            // The table is on stdout; stderr's lines would run into it.
            let table = clip(String::from_utf8_lossy(&ended.output.stdout).trim());
            return Ok(Checks::Running(last_table(&table).to_string()));
        }
        let watched = ended.output.status.success();
        let err = format!("`{gh} {}` failed: {}", args.join(" "), tail(&ended.output));
        if !watched && err.contains("no checks reported") {
            return Ok(Checks::NoneYet);
        }
        let read = ["pr", "checks", pr, "--json", "name,bucket,link"];
        let listed = self.run(&read);
        match (listed.as_deref().ok().and_then(checks_ended), watched) {
            (Some(Ended::Failed(failed)), _) => {
                let log = self.failed_log(&failed);
                Ok(Checks::Failed {
                    checks: failed,
                    log,
                })
            }
            (Some(Ended::Cancelled(checks)), _) => Ok(Checks::Cancelled { checks }),
            (Some(Ended::Passed), true) => Ok(Checks::Passed),
            (Some(Ended::Unfinished(rows)), true) => bail!(
                "`{gh} {}` ended, but these checks have not finished, so they are not taken \
                 for passed; Paja waits for CI again:\n\n{rows}",
                args.join(" ")
            ),
            (None, true) => {
                let why = listed.err().map(|e| format!(": {e:#}")).unwrap_or_default();
                bail!(
                    "`{gh} {}` did not say how each check ended{why}; check `{gh} auth status`, \
                     and Paja waits for CI again",
                    read.join(" ")
                )
            }
            (_, false) => bail!(err),
        }
    }

    // The query and how its answer is read are in `gh_forge/history.rs`.
    fn check_history(&self, pr: &str) -> Result<CheckHistory> {
        self.read_check_history(pr)
    }

    fn merge(&self, repo: &str, pr: &str, method: MergeMethod) -> Result<(), Unmerged> {
        self.merge_with(repo, pr, method, &[])
    }

    fn merge_at(
        &self,
        repo: &str,
        pr: &str,
        method: MergeMethod,
        head: &str,
    ) -> Result<(), Unmerged> {
        self.merge_with(repo, pr, method, &["--match-head-commit", head])
    }

    fn merge_commit(&self, pr: &str) -> Option<String> {
        self.run(&[
            "pr",
            "view",
            pr,
            "--json",
            "mergeCommit",
            "--jq",
            ".mergeCommit.oid",
        ])
        .ok()
        .map(|oid| oid.trim().to_string())
        .filter(|oid| (7..=64).contains(&oid.len()) && oid.chars().all(|c| c.is_ascii_hexdigit()))
    }

    // The paths, JSON and error texts of the rules are in `forge/rules.rs`.
    fn branch_rules(&self, branch: &str) -> BranchRead {
        self.read_branch_rules(branch)
    }

    fn first_release_tag(&self, prefix: &str) -> Result<Option<String>, RulesUnreadable> {
        self.read_first_release_tag(prefix)
    }

    fn tag_rulesets(&self) -> Result<Vec<TagRuleset>, RulesUnreadable> {
        self.read_tag_rulesets()
    }
}

/// `gh args` in the checkout: its output, trimmed, or an error with what it printed. Taking the
/// tamper lock's proof (`ok`) means no command can run it without the check.
pub(crate) fn gh(ok: &Untampered, args: &[&str]) -> Result<String> {
    gh_within(ok, args, None)
}

/// [`gh`], stopped once it has run for `limit`.
fn gh_within(ok: &Untampered, args: &[&str], limit: Option<Duration>) -> Result<String> {
    crate::gh::run_within(ok.path(), args, limit)
}

/// Whether `url`, as `gh issue view` prints it, is a pull request's (`.../pull/12`).
fn is_pull_url(url: &str) -> bool {
    url.trim_end_matches('/')
        .rsplit('/')
        .nth(1)
        .is_some_and(|kind| kind == "pull")
}

#[cfg(test)]
mod tests {
    use super::is_pull_url;

    #[test]
    fn a_pull_request_is_told_from_an_issue_by_its_url() {
        assert!(is_pull_url("https://github.com/acme/app/pull/20"));
        assert!(!is_pull_url("https://github.com/acme/app/issues/16"));
        assert!(!is_pull_url("https://github.com/pull/app/issues/16"));
        assert!(!is_pull_url(""));
    }
}
