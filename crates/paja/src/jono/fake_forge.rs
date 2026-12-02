//! An in-memory [`Forge`] for Jono's tests: issues, labels and comments in maps, and a way to
//! make a call fail. What Jono decides from what the forge says is tested here with no process,
//! no git and no network.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};

use super::{
    claim_on_github, get, replay_repo, sync_on, Claim, Labels, QueueRules, Race, CLAIM_SECS,
    EV_CLOSED, FETCH_LIMIT,
};
use crate::forge::{
    BranchRead, Comment, Forge, IssueState, Label, NewLabel, OpenIssue, Outside, RulesUnreadable,
    TagRuleset, Thread,
};
use crate::home::Home;

const REPO: &str = "acme/app";

#[derive(Clone)]
struct FakeIssue {
    title: String,
    body: String,
    open: bool,
    labels: BTreeSet<String>,
}

#[derive(Default)]
struct State {
    issues: BTreeMap<u64, FakeIssue>,
    /// By id, which is the order they were posted in: `(issue, body)`.
    comments: BTreeMap<u64, (u64, String)>,
    next_id: u64,
    /// The calls that fail, by method name.
    failing: BTreeSet<&'static str>,
    /// A comment someone else posts right after this factory's next one: `(issue, body)`.
    then_posted: Option<(u64, String)>,
}

#[derive(Default)]
struct FakeForge(RefCell<State>);

impl FakeForge {
    fn put(&self, number: u64, body: &str, labels: &[&str]) {
        self.0.borrow_mut().issues.insert(
            number,
            FakeIssue {
                title: format!("Issue {number}"),
                body: body.into(),
                open: true,
                labels: labels.iter().map(|l| l.to_string()).collect(),
            },
        );
    }

    fn close(&self, number: u64) {
        self.0.borrow_mut().issues.get_mut(&number).unwrap().open = false;
    }

    fn fail(&self, call: &'static str) {
        self.0.borrow_mut().failing.insert(call);
    }

    fn comment(&self, number: u64, body: &str) -> u64 {
        let mut state = self.0.borrow_mut();
        state.next_id += 1;
        let id = state.next_id;
        state.comments.insert(id, (number, body.into()));
        id
    }

    fn comments(&self, number: u64) -> Vec<String> {
        let state = self.0.borrow();
        state
            .comments
            .values()
            .filter(|(n, _)| *n == number)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn labels(&self, number: u64) -> BTreeSet<String> {
        self.0.borrow().issues[&number].labels.clone()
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

fn url(number: u64) -> String {
    format!("https://example.com/{REPO}/issues/{number}")
}

impl Forge for FakeForge {
    // Jono asks nothing of the repository's rules; `mestari/ready` judges them, tested with typed
    // values.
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

    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>> {
        self.check("open_issues")?;
        let state = self.0.borrow();
        Ok(state
            .issues
            .iter()
            .filter(|(_, i)| i.open && i.labels.contains(label))
            .take(limit)
            .map(|(number, i)| OpenIssue {
                number: *number,
                title: i.title.clone(),
                body: i.body.clone(),
                url: url(*number),
                labels: i
                    .labels
                    .iter()
                    .map(|name| Label { name: name.clone() })
                    .collect(),
            })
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
                .filter(|(_, (n, _))| *n == number)
                .map(|(id, (_, body))| Comment {
                    body: body.clone(),
                    url: format!("{}#issuecomment-{id}", url(number)),
                })
                .collect(),
        })
    }

    fn issue(&self, number: u64) -> Result<Outside> {
        self.check("issue")?;
        bail!("the fake forge doesn't draft specs (#{number})")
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
            Some(comment) => comment.1 = body.into(),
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

    fn open_issue(&self, label: &str, title: &str, body: &str) -> Result<String> {
        self.check("open_issue")?;
        let number = self.0.borrow().issues.keys().max().map_or(1, |n| n + 1);
        self.put(number, body, &[label]);
        self.0.borrow_mut().issues.get_mut(&number).unwrap().title = title.into();
        Ok(url(number))
    }
}

/// A live claim of `factory`, as another factory posts it.
fn live_claim(factory: &str) -> String {
    super::claim_text(factory, super::now_secs())
}

fn home() -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path()).unwrap();
    (dir, home)
}

#[test]
fn the_first_live_claim_wins_and_the_loser_deletes_its_own() {
    let labels = Labels::default();
    // Another factory's live claim is already there: this one loses and takes its comment off.
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.comment(5, &live_claim("bbbb"));
    match claim_on_github(&forge, &labels, 5, "aaaa").unwrap() {
        Race::LostTo(Claim { factory, .. }) => assert_eq!(factory, "bbbb"),
        other => panic!("expected a loss, got {other:?}"),
    }
    assert_eq!(forge.comments(5), [live_claim("bbbb")]);
    // The claimed label is the winner's now, so it stays.
    assert!(forge.labels(5).contains(&labels.claimed()));

    // Another factory claims right after this one: this one came first and wins, and leaves the
    // loser's comment for the loser to delete.
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.0.borrow_mut().then_posted = Some((5, live_claim("bbbb")));
    assert_eq!(
        claim_on_github(&forge, &labels, 5, "aaaa").unwrap(),
        Race::Won
    );
    assert_eq!(forge.comments(5), [live_claim("aaaa"), live_claim("bbbb")]);

    // A stale claim of another factory's doesn't hold the item.
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.comment(
        5,
        &super::claim_text("bbbb", super::now_secs() - CLAIM_SECS - 1),
    );
    assert_eq!(
        claim_on_github(&forge, &labels, 5, "aaaa").unwrap(),
        Race::Won
    );
}

#[test]
fn a_claim_that_cannot_be_read_back_is_taken_back() {
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.fail("thread");
    let err = claim_on_github(&forge, &labels, 5, "aaaa").unwrap_err();
    assert!(
        format!("{err:#}").contains("so it was not taken"),
        "{err:#}"
    );
    assert!(forge.comments(5).is_empty());
    assert!(!forge.labels(5).contains(&labels.claimed()));
}

#[test]
fn a_sync_that_reads_its_full_limit_closes_nothing() {
    let (_dir, home) = home();
    let (labels, rules) = (Labels::default(), QueueRules::default());
    let forge = FakeForge::default();
    forge.put(1, "", &["factory"]);
    sync_on(&home, &forge, &labels, &rules).unwrap();
    // #1 closes, and as many open issues as a sync reads crowd the listing: it may be cut
    // short, so the sync stops before closing anything.
    forge.close(1);
    for number in 2..2 + FETCH_LIMIT as u64 {
        forge.put(number, "", &["factory"]);
    }
    let err = sync_on(&home, &forge, &labels, &rules).unwrap_err();
    assert!(
        format!("{err:#}").contains("more than one sync reads"),
        "{err:#}"
    );
    assert!(get_item(&home, 1).open);
    let events = home.events().read_all().unwrap();
    assert!(!events.iter().any(|e| e.kind == EV_CLOSED));
    assert_eq!(replay_repo(&events, REPO).unwrap().len(), 1);
}

#[test]
fn a_dependency_outside_the_queue_that_cannot_be_read_counts_as_open() {
    let (_dir, home) = home();
    let forge = FakeForge::default();
    // #98 is closed and outside the queue; #99 can't be read (a typo, a deleted issue).
    forge.put(1, "Depends on #98, #99", &["factory"]);
    forge.put(98, "", &["bug"]);
    forge.close(98);
    sync_on(&home, &forge, &Labels::default(), &QueueRules::default()).unwrap();
    assert_eq!(get_item(&home, 1).waiting_on, [99]);
}

#[test]
fn a_sync_records_who_holds_a_claimed_or_waiting_issue() {
    let (_dir, home) = home();
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(1, "", &["factory", &labels.claimed()]);
    forge.comment(1, &live_claim("bbbb"));
    forge.put(2, "", &["factory", &labels.waiting()]);
    forge.put(3, "", &["factory"]);
    sync_on(&home, &forge, &labels, &QueueRules::default()).unwrap();
    let held = |n| get_item(&home, n).claim.map(|c| c.factory);
    assert_eq!(held(1).as_deref(), Some("bbbb"));
    assert_eq!(held(2).as_deref(), Some(super::WAITING_HOLDER));
    assert_eq!(held(3), None);
}

fn get_item(home: &Home, number: u64) -> super::WorkItem {
    get(home, REPO, number).unwrap()
}

#[test]
fn the_fake_keeps_the_forges_promises() {
    let forge = FakeForge::default();
    let url = forge.open_issue("factory", "Spec", "Body").unwrap();
    assert!(url.ends_with("/issues/1"), "{url}");
    assert!(forge.remove_label(1, "nope").is_err());
    let id = forge.post_comment(1, "hi").unwrap().unwrap();
    forge.edit_comment(id, "there").unwrap();
    assert_eq!(forge.comments(1), ["there"]);
    let found: BTreeMap<_, _> = forge
        .thread(1)
        .unwrap()
        .comments
        .iter()
        .map(|c| (crate::forge::comment_id(&c.url), c.body.clone()))
        .collect();
    assert_eq!(found, BTreeMap::from([(Some(id), "there".to_string())]));
    assert!(forge.issue(1).is_err());
}
