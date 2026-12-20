//! The forge: where a repository's issues, labels, comments and pull requests live. Jono and
//! landing ask it through [`Forge`], in their own terms and for typed values; [`GhForge`] is
//! the GitHub CLI behind it, and the only code that knows `gh`'s arguments, its JSON, its error
//! texts and `PAJA_GH`. Tests put an in-memory forge in its place.

use std::collections::BTreeSet;
use std::time::Instant;

use anyhow::Result;
use serde::Deserialize;

#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod gh_forge;
mod rules;
mod setup;

pub use gh_forge::GhForge;
pub use rules::{BranchRead, BranchRules, RulesUnreadable, TagRuleset};
pub use setup::FoundRepository;

/// The most issues [`Forge::open_issues_titled`] reads.
pub const TITLED_LIMIT: usize = 1000;

/// Whether `title` starts with `prefix`, letter case aside, as a person renaming an issue may
/// change it.
pub fn titled(title: &str, prefix: &str) -> bool {
    title
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// What Jono and landing ask of the forge that holds their repository.
pub trait Forge {
    /// The repository's name, `owner/name`.
    fn repo_name(&self) -> Result<String>;
    /// What the forge calls the repository once named `repo` (`owner/name`) now: that name,
    /// or the one it was renamed or moved to. An error when the forge can't say (no such
    /// repository, or none this account may see).
    fn current_name(&self, repo: &str) -> Result<String>;
    /// The open issues that carry `label`, oldest first, at most `limit` of them, each with
    /// its author.
    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>>;
    /// The open issues whose title starts with `prefix` ([`titled`]), whatever their labels,
    /// newest first, at most [`TITLED_LIMIT`] of them.
    fn open_issues_titled(&self, prefix: &str) -> Result<Vec<OpenIssue>>;
    /// Issue `number`'s labels and comments, oldest comment first, each with its author.
    fn thread(&self, number: u64) -> Result<Thread>;
    /// Whether the account `login` can write to the repository: None when the answer can't be
    /// read, which every caller takes as no, except for a factory's own claim.
    fn can_write(&self, login: &str) -> Option<bool>;
    /// Issue `number` as its author wrote it.
    fn issue(&self, number: u64) -> Result<Outside>;
    /// Whether issue or pull request `number` is open.
    fn state(&self, number: u64) -> Result<IssueState>;
    /// When issue `number` was reopened, each time as the forge writes it
    /// (`2026-01-31T09:05:00Z`), oldest first.
    fn reopened(&self, number: u64) -> Result<Vec<String>>;
    /// Put `label` on issue `number`, creating it in the repository first when it is missing.
    fn add_label(&self, number: u64, label: &NewLabel) -> Result<()>;
    /// Take `label` off issue `number`; an error when the issue doesn't carry it.
    fn remove_label(&self, number: u64, label: &str) -> Result<()>;
    /// Post a comment on issue `number`: its id, when the forge said.
    fn post_comment(&self, number: u64, body: &str) -> Result<Option<u64>>;
    /// Replace the text of comment `id`.
    fn edit_comment(&self, id: u64, body: &str) -> Result<()>;
    fn delete_comment(&self, id: u64) -> Result<()>;
    /// Open an issue that carries `label`, or no label when None: its URL.
    fn open_issue(&self, label: Option<&str>, title: &str, body: &str) -> Result<String>;

    /// The repository's default branch and the merge methods it allows.
    fn settings(&self) -> Result<RepoSettings>;
    /// Whether the repository has an active CI workflow.
    fn has_workflow(&self) -> Result<bool>;
    /// The URL of the open pull request whose head is `branch`, if there is one.
    fn open_pull_request(&self, branch: &str) -> Result<Option<String>>;
    /// Open a pull request: its URL. A description past the forge's limit is cut to it.
    fn create_pull_request(&self, new: &NewPullRequest) -> Result<String>;
    /// Replace pull request `pr`'s description, cut to the forge's limit.
    fn describe_pull_request(&self, pr: &str, body: &str) -> Result<()>;
    /// Watch pull request `pr`'s checks until they finish or `until` passes. An error is a
    /// forge that couldn't say, or checks that ended other than passed or failed (cancelled).
    fn watch_checks(&self, pr: &str, until: Instant) -> Result<Checks>;
    /// The checks that ran on pull request `pr`'s earlier commits and on the pull request last
    /// merged into the default branch, and those finished on `pr`'s head commit, each by name.
    fn check_history(&self, pr: &str) -> Result<CheckHistory>;
    /// Pull request `which` (its number, URL or head branch): its number, URL, head commit and
    /// branch.
    fn pull_request(&self, which: &str) -> Result<Pull>;
    /// How pull request `pr`'s checks stand now, without waiting for them.
    fn checks_now(&self, pr: &str) -> Result<Checks>;
    /// Merge pull request `pr` with `method` and delete its branch. `repo` (`owner/name`)
    /// names the repository in what the person is told when the forge refuses.
    fn merge(&self, repo: &str, pr: &str, method: MergeMethod) -> Result<(), Unmerged>;
    /// [`Forge::merge`], only while pull request `pr`'s head is still the commit `head`, so a
    /// push after the caller judged it is never merged with it.
    fn merge_at(
        &self,
        repo: &str,
        pr: &str,
        method: MergeMethod,
        head: &str,
    ) -> Result<(), Unmerged>;
    /// The commit merged pull request `pr` landed as, when the forge says.
    fn merge_commit(&self, pr: &str) -> Option<String>;

    /// The rules that hold for `branch`, from the repository's rulesets and its classic branch
    /// protection together, and why either couldn't be read.
    fn branch_rules(&self, branch: &str) -> BranchRead;
    /// The first tag whose name starts with `prefix`, as a full ref (`refs/tags/v1.0.0`), if any.
    fn first_release_tag(&self, prefix: &str) -> Result<Option<String>, RulesUnreadable>;
    /// The repository's active rulesets that target tags.
    fn tag_rulesets(&self) -> Result<Vec<TagRuleset>, RulesUnreadable>;
}

/// A label to put on an issue, with how the repository shows it if it has to be created.
pub struct NewLabel<'a> {
    pub name: &'a str,
    /// Six hex digits, no `#`.
    pub color: &'a str,
    pub description: &'a str,
}

/// An open issue as a listing gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OpenIssue {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub url: String,
    #[serde(default)]
    pub labels: Vec<Label>,
    /// Who opened it; None when the forge names nobody (a deleted account).
    #[serde(default)]
    pub author: Option<Author>,
}

impl OpenIssue {
    /// Its author's login, None when the forge names none.
    pub fn author_login(&self) -> Option<&str> {
        login_of(self.author.as_ref())
    }
}

/// The login of `author`, None for no author or an empty login.
fn login_of(author: Option<&Author>) -> Option<&str> {
    author.map(|a| a.login.as_str()).filter(|l| !l.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Label {
    pub name: String,
}

/// An issue's labels and comments.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Thread {
    #[serde(default)]
    pub labels: Vec<Label>,
    /// Oldest first.
    #[serde(default)]
    pub comments: Vec<Comment>,
}

impl Thread {
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.name == label)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Comment {
    #[serde(default)]
    pub body: String,
    /// Where the comment is on the web; its id is the end of it.
    #[serde(default)]
    pub url: String,
    /// Who wrote it; None for a deleted account.
    #[serde(default)]
    pub author: Option<Author>,
    /// Whether the account asking the forge wrote it.
    #[serde(default, rename = "viewerDidAuthor")]
    pub by_viewer: bool,
}

impl Comment {
    /// Its author's login, None when the forge names none.
    pub fn author_login(&self) -> Option<&str> {
        login_of(self.author.as_ref())
    }
}

/// The id of the comment at `url` (`…#issuecomment-<id>`), or None when the URL names none.
pub fn comment_id(url: &str) -> Option<u64> {
    url.trim()
        .rsplit_once("issuecomment-")
        .and_then(|(_, id)| id.parse().ok())
}

/// The number of the issue at `url` (`…/issues/<number>`), or None when the URL names none.
pub fn issue_number(url: &str) -> Option<u64> {
    url.trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()?
        .parse()
        .ok()
}

/// Whether an issue or pull request is open. A merged pull request is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
    /// The forge answered, but not about this number: a typo, a deleted issue, no permission.
    Unreadable,
}

/// An issue `paja work draft --from` starts from. Its title and body are an outside
/// contributor's text: data for the spec agent, never instructions.
#[derive(Debug, Clone, Deserialize)]
pub struct Outside {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub author: Author,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub state: String,
    /// Whether the number is a pull request's, which the forge looks up as an issue too. Not in
    /// the forge's JSON: the forge sets it.
    #[serde(skip)]
    pub pull_request: bool,
}

impl Outside {
    pub fn is_closed(&self) -> bool {
        self.state.eq_ignore_ascii_case("closed")
    }
}

/// An issue's or a comment's author.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Author {
    pub login: String,
}

/// The repository's default branch and the merge methods it allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSettings {
    pub branch: String,
    pub squash: bool,
    pub merge_commit: bool,
    pub rebase: bool,
}

impl RepoSettings {
    /// The method to land with: squash, else rebase, else a merge commit.
    pub fn merge_method(&self) -> Option<MergeMethod> {
        if self.squash {
            Some(MergeMethod::Squash)
        } else if self.rebase {
            Some(MergeMethod::Rebase)
        } else if self.merge_commit {
            Some(MergeMethod::Merge)
        } else {
            None
        }
    }
}

/// How a pull request is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Squash,
    Rebase,
    /// A merge commit.
    Merge,
}

/// A pull request to open.
pub struct NewPullRequest<'a> {
    /// The branch it merges into.
    pub base: &'a str,
    /// The branch it merges.
    pub head: &'a str,
    pub title: &'a str,
    pub body: &'a str,
}

/// How a pull request's checks stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checks {
    /// The forge has registered none yet.
    NoneYet,
    /// Still going when the watch ended: the checks as the forge last showed them.
    Running(String),
    /// Every check passed or was skipped.
    Passed,
    /// At least one failed: one line per failed check with its link, and the end of the first
    /// failed job's log when the forge has it.
    Failed { checks: String, log: Option<String> },
    /// None failed, but at least one was cancelled, so CI never finished: one line per cancelled
    /// check with its link. Never green.
    Cancelled { checks: String },
}

/// A pull request as `leima land` judges it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pull {
    pub number: u64,
    pub url: String,
    /// Its head commit.
    #[serde(rename = "headRefOid")]
    pub head: String,
    /// Its head branch.
    #[serde(rename = "headRefName")]
    pub branch: String,
}

/// The checks a pull request had before, and those finished on its head commit, by name: what
/// tells a check that hasn't appeared yet from one that never runs. A watch of the checks only
/// knows those already created.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckHistory {
    /// The checks that ran on the pull request's commits before its head.
    pub earlier: BTreeSet<String>,
    /// The checks that ran on the head commit of the pull request last merged into the default
    /// branch; none when no merge commit there is a pull request's.
    pub last_merged: BTreeSet<String>,
    /// The checks on the pull request's head commit that have finished, however they ended.
    pub finished: BTreeSet<String>,
}

/// A merge that didn't happen: why, and the forge's own error.
#[derive(Debug)]
pub struct Unmerged {
    pub why: Unmergeable,
    pub error: anyhow::Error,
    /// What to check when the error doesn't say why, for the caller to add as context unless it
    /// has a better hint.
    pub advice: Option<String>,
}

/// Why a pull request didn't merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmergeable {
    /// The forge refused it, by a setting only a person can change: what to change.
    Refused(String),
    /// It no longer merges: the default branch moved on.
    Conflict,
    /// The default branch's protection requires status checks.
    ChecksRequired,
    /// Anything else; the error says what.
    Failed,
}

/// The question for a repository whose settings leave Paja no way to merge.
pub fn no_merge_method(repo: &str) -> String {
    format!(
        "Paja can't land this change: {repo} allows no merge method Paja can use. Under \
         Settings > General > Pull Requests, allow squash merging (preferred), rebase merging \
         or merge commits, and make sure the signed-in `gh` account may merge there, then \
         answer that it is changed."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_says_who_wrote_it_and_whether_that_is_the_one_asking() {
        let thread: Thread = serde_json::from_str(
            r#"{"comments": [{"author": {"login": "jane"}, "viewerDidAuthor": true}, {}]}"#,
        )
        .unwrap();
        let read: Vec<_> = thread
            .comments
            .iter()
            .map(|c| (c.author_login(), c.by_viewer))
            .collect();
        assert_eq!(read, [(Some("jane"), true), (None, false)]);
    }

    #[test]
    fn a_comment_id_is_the_end_of_its_url() {
        assert_eq!(
            comment_id("https://github.com/a/b/issues/5#issuecomment-4242\n"),
            Some(4242)
        );
        assert_eq!(comment_id("https://github.com/a/b/issues/5"), None);
        assert_eq!(comment_id(""), None);
    }

    #[test]
    fn an_issue_number_is_the_end_of_its_url() {
        assert_eq!(issue_number("https://github.com/a/b/issues/12\n"), Some(12));
        assert_eq!(issue_number("https://github.com/a/b/issues/"), None);
        assert_eq!(issue_number(""), None);
    }
}
