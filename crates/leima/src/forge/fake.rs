//! An in-memory [`Forge`] for tests: issues, labels, comments and pull requests in maps, the
//! checks a watch finds, and a way to make a call fail. What Jono and landing decide from what
//! the forge says is tested on it with no process, no git and no network.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use anyhow::{anyhow, bail, Result};

use super::{
    Author, BranchRead, CheckHistory, Checks, Comment, Forge, IssueState, Label, MergeMethod,
    NewLabel, NewPullRequest, OpenIssue, Outside, Pull, RepoSettings, RulesUnreadable, TagRuleset,
    Thread, Unmergeable, Unmerged, TITLED_LIMIT,
};

pub const REPO: &str = "acme/app";

#[derive(Clone)]
pub struct FakeIssue {
    pub title: String,
    pub body: String,
    pub open: bool,
    pub labels: BTreeSet<String>,
    /// Who opened it: [`LOGIN`] unless a test names another; None for a deleted account.
    pub author: Option<String>,
    /// Whether the number is a pull request's, which the forge looks up as an issue too.
    pub pull_request: bool,
}

/// A pull request: the branch it merges, its description, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakePull {
    pub head: String,
    pub base: String,
    pub body: String,
    pub open: bool,
    /// The method it was merged with.
    pub merged: Option<MergeMethod>,
}

/// The account comments are posted by unless a test names another; it can write.
pub const LOGIN: &str = "factory-account";

/// A comment on an issue.
#[derive(Clone)]
pub struct FakeComment {
    pub issue: u64,
    pub body: String,
    pub author: Option<String>,
}

#[derive(Default)]
pub struct State {
    pub issues: BTreeMap<u64, FakeIssue>,
    /// By id, which is the order they were posted in.
    pub comments: BTreeMap<u64, FakeComment>,
    pub next_id: u64,
    /// The accounts that can't write to the repository; every other one can.
    pub read_only: BTreeSet<String>,
    /// The accounts whose permission can't be read.
    pub unreadable: BTreeSet<String>,
    /// Each login whose permission was asked, in turn.
    pub asked: Vec<String>,
    /// The calls that fail, by method name.
    pub failing: BTreeSet<&'static str>,
    /// What [`Forge::current_name`] answers for each old name; [`REPO`] is its own.
    pub names: BTreeMap<String, String>,
    /// A comment someone else posts right after this factory's next one: `(issue, body)`.
    pub then_posted: Option<(u64, String)>,
    /// The repository's settings; `main` with squash merging when unset.
    pub settings: Option<RepoSettings>,
    pub workflow: bool,
    /// By URL.
    pub pulls: BTreeMap<String, FakePull>,
    /// What each watch of a pull request's checks finds, in turn; the last stays.
    pub checks: Vec<Checks>,
    /// How many times the checks were watched.
    pub watched: usize,
    /// What each read of a pull request's check history finds, in turn; the last stays. None
    /// before, and nothing finished on the head, when empty.
    pub history: Vec<CheckHistory>,
    /// Why the next merge fails, when it does.
    pub unmergeable: Option<Unmergeable>,
    /// The head commit the last [`Forge::merge_at`] was pinned to.
    pub merged_at: Option<String>,
    /// Each pull request's head commit, where a test sets one: [`Forge::merge_at`] refuses
    /// another.
    pub heads: BTreeMap<String, String>,
}

#[derive(Default)]
pub struct FakeForge(pub RefCell<State>);

impl FakeForge {
    pub fn put(&self, number: u64, body: &str, labels: &[&str]) {
        self.0.borrow_mut().issues.insert(
            number,
            FakeIssue {
                title: format!("Issue {number}"),
                body: body.into(),
                open: true,
                labels: labels.iter().map(|l| l.to_string()).collect(),
                author: Some(LOGIN.into()),
                pull_request: false,
            },
        );
    }

    /// An open pull request numbered `number`, as the forge's issue lookups see it.
    pub fn put_pull_request(&self, number: u64) {
        self.put(number, "", &[]);
        self.with_issue(number, |i| i.pull_request = true).unwrap();
    }

    /// Issue `number`, opened by `author` instead.
    pub fn put_by(&self, number: u64, body: &str, labels: &[&str], author: Option<&str>) {
        self.put(number, body, labels);
        self.with_issue(number, |i| i.author = author.map(str::to_string))
            .unwrap();
    }

    /// Replace issue `number`'s text, as its author editing it.
    pub fn edit(&self, number: u64, body: &str) {
        self.with_issue(number, |i| i.body = body.into()).unwrap();
    }

    pub fn close(&self, number: u64) {
        self.0.borrow_mut().issues.get_mut(&number).unwrap().open = false;
    }

    pub fn fail(&self, call: &'static str) {
        self.0.borrow_mut().failing.insert(call);
    }

    /// A comment by [`LOGIN`]: its id.
    pub fn comment(&self, number: u64, body: &str) -> u64 {
        self.comment_by(number, body, Some(LOGIN))
    }

    /// A comment by `author` (None: a deleted account): its id.
    pub fn comment_by(&self, number: u64, body: &str, author: Option<&str>) -> u64 {
        let mut state = self.0.borrow_mut();
        state.next_id += 1;
        let id = state.next_id;
        let comment = FakeComment {
            issue: number,
            body: body.into(),
            author: author.map(str::to_string),
        };
        state.comments.insert(id, comment);
        id
    }

    pub fn comments(&self, number: u64) -> Vec<String> {
        let state = self.0.borrow();
        state
            .comments
            .values()
            .filter(|c| c.issue == number)
            .map(|c| c.body.clone())
            .collect()
    }

    pub fn labels(&self, number: u64) -> BTreeSet<String> {
        self.0.borrow().issues[&number].labels.clone()
    }

    /// An open pull request of `head` into `main` already there: its URL.
    pub fn put_pull(&self, head: &str, body: &str) -> String {
        let mut state = self.0.borrow_mut();
        let url = pull_url(state.pulls.len() + 1);
        state.pulls.insert(
            url.clone(),
            FakePull {
                head: head.into(),
                base: "main".into(),
                body: body.into(),
                open: true,
                merged: None,
            },
        );
        url
    }

    pub fn pulls(&self) -> BTreeMap<String, FakePull> {
        self.0.borrow().pulls.clone()
    }

    fn check(&self, call: &'static str) -> Result<()> {
        if self.0.borrow().failing.contains(call) {
            bail!("the forge failed {call}");
        }
        Ok(())
    }

    fn with_issue<T>(&self, number: u64, f: impl FnOnce(&mut FakeIssue) -> T) -> Result<T> {
        match self.0.borrow_mut().issues.get_mut(&number) {
            Some(issue) => Ok(f(issue)),
            None => bail!("no issue #{number}"),
        }
    }
}

/// Issue `number` as a listing gives it.
fn listed(number: u64, i: &FakeIssue) -> OpenIssue {
    OpenIssue {
        number,
        title: i.title.clone(),
        body: i.body.clone(),
        url: url(number),
        labels: i
            .labels
            .iter()
            .map(|name| Label { name: name.clone() })
            .collect(),
        author: i.author.clone().map(|login| Author { login }),
    }
}

fn url(number: u64) -> String {
    format!("https://example.com/{REPO}/issues/{number}")
}

fn pull_url(number: usize) -> String {
    format!("https://example.com/{REPO}/pull/{number}")
}

impl Forge for FakeForge {
    // Jono and landing ask nothing of the repository's rules; `mestari/ready` judges them,
    // tested with typed values.
    fn branch_rules(&self, _branch: &str) -> BranchRead {
        BranchRead::default()
    }

    fn first_release_tag(&self, _prefix: &str) -> Result<Option<String>, RulesUnreadable> {
        Ok(None)
    }

    fn tag_rulesets(&self) -> Result<Vec<TagRuleset>, RulesUnreadable> {
        Ok(Vec::new())
    }

    fn repo_name(&self) -> Result<String> {
        self.check("repo_name")?;
        Ok(REPO.into())
    }

    fn current_name(&self, repo: &str) -> Result<String> {
        self.check("current_name")?;
        let state = self.0.borrow();
        match state.names.get(repo) {
            Some(name) => Ok(name.clone()),
            None if repo == REPO => Ok(REPO.into()),
            None => bail!("no repository {repo}"),
        }
    }

    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>> {
        self.check("open_issues")?;
        let state = self.0.borrow();
        Ok(state
            .issues
            .iter()
            .filter(|(_, i)| i.open && i.labels.contains(label))
            .take(limit)
            .map(|(number, i)| listed(*number, i))
            .collect())
    }

    fn open_issues_titled(&self, prefix: &str) -> Result<Vec<OpenIssue>> {
        self.check("open_issues_titled")?;
        let state = self.0.borrow();
        Ok(state
            .issues
            .iter()
            .rev()
            .filter(|(_, i)| i.open && super::titled(&i.title, prefix))
            .take(TITLED_LIMIT)
            .map(|(number, i)| listed(*number, i))
            .collect())
    }

    fn thread(&self, number: u64) -> Result<Thread> {
        self.check("thread")?;
        let labels = self.with_issue(number, |i| i.labels.clone())?;
        let state = self.0.borrow();
        Ok(Thread {
            labels: labels.into_iter().map(|name| Label { name }).collect(),
            comments: state
                .comments
                .iter()
                .filter(|(_, c)| c.issue == number)
                .map(|(id, c)| Comment {
                    body: c.body.clone(),
                    url: format!("{}#issuecomment-{id}", url(number)),
                    author: c.author.clone().map(|login| Author { login }),
                    by_viewer: c.author.as_deref() == Some(LOGIN),
                })
                .collect(),
        })
    }

    fn can_write(&self, login: &str) -> Option<bool> {
        let mut state = self.0.borrow_mut();
        state.asked.push(login.into());
        (!state.unreadable.contains(login)).then(|| !state.read_only.contains(login))
    }

    fn issue(&self, number: u64) -> Result<Outside> {
        self.check("issue")?;
        let issue = self.with_issue(number, |i| i.clone())?;
        Ok(Outside {
            number,
            title: issue.title,
            body: issue.body,
            // A deleted account is `ghost` on GitHub.
            author: Author {
                login: issue.author.unwrap_or_else(|| "ghost".into()),
            },
            url: url(number),
            state: if issue.open { "OPEN" } else { "CLOSED" }.into(),
            pull_request: issue.pull_request,
        })
    }

    fn state(&self, number: u64) -> Result<IssueState> {
        self.check("state")?;
        Ok(match self.0.borrow().issues.get(&number) {
            Some(issue) if issue.open => IssueState::Open,
            Some(_) => IssueState::Closed,
            None => IssueState::Unreadable,
        })
    }

    fn reopened(&self, _number: u64) -> Result<Vec<String>> {
        self.check("reopened")?;
        Ok(Vec::new())
    }

    fn add_label(&self, number: u64, label: &NewLabel) -> Result<()> {
        self.check("add_label")?;
        self.with_issue(number, |i| i.labels.insert(label.name.into()))
            .map(drop)
    }

    fn remove_label(&self, number: u64, label: &str) -> Result<()> {
        self.check("remove_label")?;
        if !self.with_issue(number, |i| i.labels.remove(label))? {
            bail!("#{number} has no label {label}");
        }
        Ok(())
    }

    fn post_comment(&self, number: u64, body: &str) -> Result<Option<u64>> {
        self.check("post_comment")?;
        self.with_issue(number, |_| ())?;
        let id = self.comment(number, body);
        let then = self.0.borrow_mut().then_posted.take();
        if let Some((n, other)) = then {
            self.comment(n, &other);
        }
        Ok(Some(id))
    }

    fn edit_comment(&self, id: u64, body: &str) -> Result<()> {
        self.check("edit_comment")?;
        match self.0.borrow_mut().comments.get_mut(&id) {
            Some(comment) => comment.body = body.into(),
            None => bail!("no comment {id}"),
        }
        Ok(())
    }

    fn delete_comment(&self, id: u64) -> Result<()> {
        self.check("delete_comment")?;
        match self.0.borrow_mut().comments.remove(&id) {
            Some(_) => Ok(()),
            None => bail!("no comment {id}"),
        }
    }

    fn open_issue(&self, label: Option<&str>, title: &str, body: &str) -> Result<String> {
        self.check("open_issue")?;
        let number = self.0.borrow().issues.keys().max().map_or(1, |n| n + 1);
        self.put(number, body, &label.into_iter().collect::<Vec<_>>());
        self.0.borrow_mut().issues.get_mut(&number).unwrap().title = title.into();
        Ok(url(number))
    }

    fn settings(&self) -> Result<RepoSettings> {
        self.check("settings")?;
        Ok(self.0.borrow().settings.clone().unwrap_or(RepoSettings {
            branch: "main".into(),
            squash: true,
            merge_commit: false,
            rebase: false,
        }))
    }

    fn has_workflow(&self) -> Result<bool> {
        self.check("has_workflow")?;
        Ok(self.0.borrow().workflow)
    }

    fn open_pull_request(&self, branch: &str) -> Result<Option<String>> {
        self.check("open_pull_request")?;
        let state = self.0.borrow();
        Ok(state
            .pulls
            .iter()
            .find(|(_, p)| p.open && p.head == branch)
            .map(|(url, _)| url.clone()))
    }

    fn create_pull_request(&self, new: &NewPullRequest) -> Result<String> {
        self.check("create_pull_request")?;
        let url = self.put_pull(new.head, new.body);
        self.0.borrow_mut().pulls.get_mut(&url).unwrap().base = new.base.into();
        Ok(url)
    }

    fn describe_pull_request(&self, pr: &str, body: &str) -> Result<()> {
        self.check("describe_pull_request")?;
        match self.0.borrow_mut().pulls.get_mut(pr) {
            Some(pull) => pull.body = body.into(),
            None => bail!("no pull request {pr}"),
        }
        Ok(())
    }

    fn watch_checks(&self, pr: &str, _until: Instant) -> Result<Checks> {
        self.check("watch_checks")?;
        let mut state = self.0.borrow_mut();
        if !state.pulls.contains_key(pr) {
            bail!("no pull request {pr}");
        }
        state.watched += 1;
        let found = match state.checks.len() {
            0 => Checks::Passed,
            1 => state.checks[0].clone(),
            _ => state.checks.remove(0),
        };
        Ok(found)
    }

    fn pull_request(&self, which: &str) -> Result<Pull> {
        self.check("pull_request")?;
        let state = self.0.borrow();
        let by_number = format!("/{which}");
        let (url, pull) = state
            .pulls
            .iter()
            .find(|(url, p)| {
                *url == which || url.ends_with(&by_number) || (p.open && p.head == which)
            })
            .ok_or_else(|| anyhow!("no pull request {which}"))?;
        Ok(Pull {
            number: url
                .rsplit('/')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0),
            url: url.clone(),
            head: state.heads.get(url).cloned().unwrap_or_default(),
            branch: pull.head.clone(),
        })
    }

    fn checks_now(&self, pr: &str) -> Result<Checks> {
        self.check("checks_now")?;
        let state = self.0.borrow();
        if !state.pulls.contains_key(pr) {
            bail!("no pull request {pr}");
        }
        Ok(state.checks.first().cloned().unwrap_or(Checks::Passed))
    }

    fn check_history(&self, pr: &str) -> Result<CheckHistory> {
        self.check("check_history")?;
        let mut state = self.0.borrow_mut();
        if !state.pulls.contains_key(pr) {
            bail!("no pull request {pr}");
        }
        Ok(match state.history.len() {
            0 => CheckHistory::default(),
            1 => state.history[0].clone(),
            _ => state.history.remove(0),
        })
    }

    fn merge(&self, _repo: &str, pr: &str, method: MergeMethod) -> Result<(), Unmerged> {
        let mut state = self.0.borrow_mut();
        if let Some(why) = state.unmergeable.take() {
            let error = anyhow!("the forge didn't merge {pr}");
            let advice = None;
            return Err(Unmerged { why, error, advice });
        }
        match state.pulls.get_mut(pr) {
            Some(pull) if pull.open => {
                pull.open = false;
                pull.merged = Some(method);
                Ok(())
            }
            _ => Err(Unmerged {
                why: Unmergeable::Failed,
                error: anyhow!("no open pull request {pr}"),
                advice: None,
            }),
        }
    }

    fn merge_at(
        &self,
        repo: &str,
        pr: &str,
        method: MergeMethod,
        head: &str,
    ) -> Result<(), Unmerged> {
        {
            let mut state = self.0.borrow_mut();
            if state.heads.get(pr).is_some_and(|now| now != head) {
                return Err(Unmerged {
                    why: Unmergeable::Failed,
                    error: anyhow!("the head of {pr} is no longer {head}"),
                    advice: None,
                });
            }
            state.merged_at = Some(head.to_string());
        }
        self.merge(repo, pr, method)
    }

    fn merge_commit(&self, pr: &str) -> Option<String> {
        let state = self.0.borrow();
        state.pulls.get(pr)?.merged.map(|_| "abc1234".to_string())
    }
}

#[test]
fn the_fake_keeps_the_forges_promises_for_pull_requests() {
    let forge = FakeForge::default();
    let new = NewPullRequest {
        base: "main",
        head: "paja/w",
        title: "T",
        body: "B",
    };
    let url = forge.create_pull_request(&new).unwrap();
    assert_eq!(
        forge.open_pull_request("paja/w").unwrap(),
        Some(url.clone())
    );
    assert_eq!(forge.open_pull_request("other").unwrap(), None);
    forge.describe_pull_request(&url, "C").unwrap();
    assert_eq!(forge.pulls()[&url].body, "C");
    assert!(forge.merge(REPO, &url, MergeMethod::Squash).is_ok());
    assert!(forge.merge_commit(&url).is_some());
    // Merged, it is no longer the branch's open pull request, and can't merge again.
    assert_eq!(forge.open_pull_request("paja/w").unwrap(), None);
    assert!(forge.merge(REPO, &url, MergeMethod::Squash).is_err());
}
