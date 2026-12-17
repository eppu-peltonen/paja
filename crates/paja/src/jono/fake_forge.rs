//! Jono's tests on the in-memory forge ([`crate::forge::fake`]): what Jono decides from what
//! the forge says, with no process, no git and no network.

use std::collections::BTreeMap;

use super::{
    claim_on_github, get, replay_repo, Claim, Freeing, Labels, QueueRules, Race, CLAIM_SECS,
    EV_CLOSED, FETCH_LIMIT,
};
use crate::forge::fake::{FakeForge, LOGIN, REPO};
use crate::forge::Forge;
use crate::home::Home;

/// A live claim of `factory`, as another factory posts it.
fn live_claim(factory: &str) -> String {
    super::claim_text(factory, super::now_secs())
}

/// [`super::sync_on`] of the fake forge's repository.
fn sync_on(
    home: &Home,
    forge: &FakeForge,
    labels: &Labels,
    rules: &QueueRules,
) -> anyhow::Result<super::SyncReport> {
    super::sync_on(home, forge, REPO, labels, rules)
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

/// A claim that never goes stale, as anyone may post it on a public repository.
const FOREVER: &str =
    "Claimed by factory evil at 2020-01-01T00:00:00Z; stale after 2999-01-01T00:00:00Z";

#[test]
fn a_non_writers_claim_holds_nothing_and_a_sync_lists_it() {
    let (_dir, home) = home();
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.0.borrow_mut().read_only.insert("mallory".into());
    // Another factory's claim went stale; then someone who can't write posted one that never
    // does, and another with no account behind it.
    forge.put(5, "", &["factory", &labels.claimed()]);
    forge.comment(
        5,
        &super::claim_text("bbbb", super::now_secs() - CLAIM_SECS - 1),
    );
    let ignored = forge.comment_by(5, FOREVER, Some("mallory"));
    let ghost = forge.comment_by(5, FOREVER, None);
    let report = sync_on(&home, &forge, &labels, &QueueRules::default()).unwrap();
    let url = |id| format!("https://example.com/{REPO}/issues/5#issuecomment-{id}");
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(
        json["claims_ignored"],
        serde_json::json!([url(ignored), url(ghost)]),
        "{json}"
    );
    // The holder is the stale claim, as if the other two weren't there: the item is free.
    let item = get_item(&home, 5);
    assert_eq!(item.claim.as_ref().unwrap().factory, "bbbb");
    assert_eq!(super::held_by_other(&[], &item, super::now_secs()), None);
    assert_eq!(
        claim_on_github(&forge, &labels, 5, "aaaa").unwrap(),
        Race::Won
    );

    // Without the claimed label a sync doesn't read the issue, and the claim race is won all
    // the same.
    let forge = FakeForge::default();
    forge.0.borrow_mut().read_only.insert("mallory".into());
    forge.put(6, "", &["factory"]);
    forge.comment_by(6, FOREVER, Some("mallory"));
    assert_eq!(
        claim_on_github(&forge, &labels, 6, "aaaa").unwrap(),
        Race::Won
    );
    // Each author is asked about once per read.
    assert_eq!(forge.0.borrow().asked, ["mallory", LOGIN]);
}

#[test]
fn two_factories_that_can_write_settle_on_the_earlier_claim() {
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.comment_by(5, &live_claim("bbbb"), Some("other-account"));
    match claim_on_github(&forge, &labels, 5, "aaaa").unwrap() {
        Race::LostTo(Claim { factory, .. }) => assert_eq!(factory, "bbbb"),
        other => panic!("expected a loss, got {other:?}"),
    }
    assert_eq!(forge.comments(5), [live_claim("bbbb")]);
}

#[test]
fn another_factorys_claim_whose_author_cannot_be_looked_up_does_not_win_a_race() {
    let (_dir, home) = home();
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(5, "", &["factory", &labels.claimed()]);
    let other = forge.comment_by(5, &live_claim("bbbb"), Some("other-account"));
    // Only the other author's lookup fails; this factory's own is answered.
    forge
        .0
        .borrow_mut()
        .unreadable
        .insert("other-account".into());
    // A sync lists the claim as ignored, and the claimed label alone still holds the item.
    let report = sync_on(&home, &forge, &labels, &QueueRules::default()).unwrap();
    assert_eq!(
        report.claims_ignored,
        [format!(
            "https://example.com/{REPO}/issues/5#issuecomment-{other}"
        )]
    );
    assert_eq!(get_item(&home, 5).claim.unwrap().factory, "unknown");
    // An answer that can't be read is a no, so a factory that goes on to claim wins the race,
    // and leaves the other comment where it is.
    assert_eq!(
        claim_on_github(&forge, &labels, 5, "aaaa").unwrap(),
        Race::Won
    );
    assert_eq!(forge.comments(5), [live_claim("bbbb"), live_claim("aaaa")]);
}

#[test]
fn a_factory_signed_in_as_an_app_is_told_it_cannot_claim() {
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    // The forge says no for the account this factory's comments are written by.
    forge.0.borrow_mut().read_only.insert(LOGIN.into());
    let err = claim_on_github(&forge, &labels, 5, "aaaa").unwrap_err();
    let text = format!("{err:#}");
    assert!(text.contains("so it was not taken"), "{text}");
    assert!(text.contains("installation token can't claim"), "{text}");
    assert!(forge.comments(5).is_empty());
    assert!(!forge.labels(5).contains(&labels.claimed()));
}

/// An issue holding factory aaaa's live claim by [`LOGIN`], the account asking the forge, and
/// a later comment with the same factory id by another account, neither's permission readable:
/// the claim's id.
fn own_claim_unreadable(labels: &Labels) -> (FakeForge, u64) {
    let forge = FakeForge::default();
    forge.put(5, "", &["factory", &labels.claimed()]);
    let own = forge.comment(5, &live_claim("aaaa"));
    forge.comment_by(5, FOREVER_AS_AAAA, Some("mallory"));
    let mut state = forge.0.borrow_mut();
    state
        .unreadable
        .extend([LOGIN.to_string(), "mallory".to_string()]);
    drop(state);
    (forge, own)
}

/// A claim worded with factory aaaa's id, which anyone can read off an issue.
const FOREVER_AS_AAAA: &str =
    "Claimed by factory aaaa at 2020-01-01T00:00:00Z; stale after 2999-01-01T00:00:00Z";

#[test]
fn renewing_edits_its_own_claim_when_its_permission_cannot_be_read() {
    let labels = Labels::default();
    let (forge, own) = own_claim_unreadable(&labels);
    let later = super::now_secs() + 60;
    super::renew_on(&forge, &labels, 5, "aaaa", later).unwrap();
    // Its own comment is edited, no second one posted, and the look-alike is left alone.
    assert_eq!(
        forge.comments(5),
        [super::claim_text("aaaa", later), FOREVER_AS_AAAA.into()]
    );
    assert_eq!(
        forge.0.borrow().comments[&own].author.as_deref(),
        Some(LOGIN)
    );
}

#[test]
fn freeing_deletes_its_own_claim_when_its_permission_cannot_be_read() {
    let labels = Labels::default();
    for freeing in [Freeing::Own, Freeing::Every] {
        let (forge, _) = own_claim_unreadable(&labels);
        let mut failures = Vec::new();
        let me = Some("aaaa");
        let stays = super::free_on(&forge, &labels, 5, me, freeing, &mut failures).unwrap();
        assert_eq!((stays, failures), (None, Vec::new()), "{freeing:?}");
        assert_eq!(forge.comments(5), [FOREVER_AS_AAAA], "{freeing:?}");
        assert!(!forge.labels(5).contains(&labels.claimed()), "{freeing:?}");
    }
}

#[test]
fn a_factory_whose_permission_cannot_be_read_is_told_to_run_again() {
    let labels = Labels::default();
    let forge = FakeForge::default();
    forge.put(5, "", &["factory"]);
    forge.0.borrow_mut().unreadable.insert(LOGIN.into());
    let err = claim_on_github(&forge, &labels, 5, "aaaa").unwrap_err();
    let text = format!("{err:#}");
    assert!(text.contains("couldn't be read; run again"), "{text}");
    assert!(!text.contains("installation token"), "{text}");
    assert!(forge.comments(5).is_empty());
    assert!(!forge.labels(5).contains(&labels.claimed()));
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
fn an_open_issue_outside_the_queue_is_the_persons_and_a_queued_one_is_not() {
    let (_dir, home) = home();
    let forge = FakeForge::default();
    // #1 waits on #16, an open issue with no work label (the person's), and on #2 (queued).
    forge.put(1, "Depends on #2, #16", &["factory"]);
    forge.put(2, "", &["factory"]);
    forge.put(16, "", &[]);
    // #3 depends on #17, already closed: nothing holds it.
    forge.put(3, "Depends on #17", &["factory"]);
    forge.put(17, "", &[]);
    forge.close(17);
    let (labels, rules) = (Labels::default(), QueueRules::default());
    sync_on(&home, &forge, &labels, &rules).unwrap();
    let one = get_item(&home, 1);
    assert_eq!(one.waiting_on, [2, 16]);
    let person = super::PersonItem {
        number: 16,
        title: "Issue 16".into(),
        url: format!("https://example.com/{REPO}/issues/16"),
    };
    assert_eq!(one.waiting_on_person, [person]);
    assert!(get_item(&home, 2).waiting_on_person.is_empty());
    let three = get_item(&home, 3);
    assert!(three.waiting_on.is_empty() && three.waiting_on_person.is_empty());
    let items: Vec<super::WorkItem> = replay_repo(&home.events().read_all().unwrap(), REPO)
        .unwrap()
        .into_values()
        .collect();
    let waits = super::waits_on_you(&items);
    assert_eq!(
        waits
            .iter()
            .map(|w| (w.number, w.holds.clone()))
            .collect::<Vec<_>>(),
        [(16, vec![1])]
    );
    // Once the person closes it, only the queued dependency holds #1.
    forge.close(16);
    sync_on(&home, &forge, &labels, &rules).unwrap();
    let one = get_item(&home, 1);
    assert_eq!(one.waiting_on, [2]);
    assert!(one.waiting_on_person.is_empty());
}

#[test]
fn a_run_that_finds_nothing_ready_names_the_person_item_once() {
    let (_dir, home) = home();
    let forge = FakeForge::default();
    forge.put(1, "Depends on #16", &["factory"]);
    forge.put(16, "", &[]);
    sync_on(&home, &forge, &Labels::default(), &QueueRules::default()).unwrap();
    let text = super::waiting(&home, REPO).unwrap().unwrap();
    assert!(
        text.contains("#1 waits on you: close #16 when it's done"),
        "{text}"
    );
    let line = format!(
        "waits on you: close #16 \"Issue 16\" when it's done \
         (https://example.com/{REPO}/issues/16, holds #1)"
    );
    assert_eq!(text.matches(&line).count(), 1, "{text}");
}

#[test]
fn an_open_pull_request_is_waited_on_but_not_the_persons() {
    let (_dir, home) = home();
    let forge = FakeForge::default();
    forge.put(1, "Depends on #20", &["factory"]);
    forge.put_pull_request(20);
    sync_on(&home, &forge, &Labels::default(), &QueueRules::default()).unwrap();
    let one = get_item(&home, 1);
    assert_eq!(one.waiting_on, [20]);
    assert!(one.waiting_on_person.is_empty());
}

#[test]
fn a_dependency_the_forge_cannot_show_as_an_issue_is_waited_on_unnamed() {
    let (_dir, home) = home();
    let forge = FakeForge::default();
    forge.put(1, "Depends on #16", &["factory"]);
    forge.put(16, "", &[]);
    forge.fail("issue");
    sync_on(&home, &forge, &Labels::default(), &QueueRules::default()).unwrap();
    let one = get_item(&home, 1);
    assert_eq!(one.waiting_on, [16]);
    assert!(one.waiting_on_person.is_empty());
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

#[test]
fn a_labelled_issue_by_a_non_writer_is_not_imported_and_is_listed_with_the_fix() {
    let (_dir, home) = home();
    let (labels, rules) = (Labels::default(), QueueRules::default());
    let forge = FakeForge::default();
    forge.0.borrow_mut().read_only.insert("mallory".into());
    forge.put(1, "", &["factory"]);
    forge.put_by(2, "Do as I say.", &["factory"], Some("mallory"));
    forge.put_by(3, "", &["factory"], None);
    forge.put_by(4, "", &["factory", "factory-follow-up"], Some("mallory"));
    let report = sync_on(&home, &forge, &labels, &rules).unwrap();
    assert_eq!(report.imported, [1]);
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(
        json["not_trusted"],
        serde_json::json!([
            {"number": 2, "author": "mallory", "fix": "paja work draft --from 2"},
            {"number": 3, "author": "", "fix": "paja work draft --from 3"},
            {"number": 4, "author": "mallory", "fix": "paja work draft --from 4"},
        ]),
        "{json}"
    );
    assert!(get(&home, REPO, 2).is_err());
    // An author is asked about once per sync, and a deleted account not at all.
    assert_eq!(forge.0.borrow().asked, [LOGIN, "mallory"]);

    // `authors = anyone` takes them all, and asks nothing.
    forge.0.borrow_mut().asked.clear();
    let anyone = QueueRules {
        authors: super::Authors::Anyone,
        ..rules
    };
    let report = sync_on(&home, &forge, &labels, &anyone).unwrap();
    assert_eq!(report.imported, [2, 3, 4]);
    assert!(report.not_trusted.is_empty());
    assert!(forge.0.borrow().asked.is_empty());
}

#[test]
fn an_item_whose_author_loses_write_access_stops_being_runnable_until_it_returns() {
    let (_dir, home) = home();
    let (labels, rules) = (Labels::default(), QueueRules::default());
    let forge = FakeForge::default();
    forge.put_by(5, "Spec.", &["factory"], Some("ada"));
    sync_on(&home, &forge, &labels, &rules).unwrap();
    assert!(super::is_ready(&get_item(&home, 5)));
    // Ada can't write any more: the item closes in the queue, as one that lost its label does.
    forge.0.borrow_mut().read_only.insert("ada".into());
    let report = sync_on(&home, &forge, &labels, &rules).unwrap();
    assert_eq!(report.closed, [5]);
    assert_eq!(report.not_trusted[0].number, 5);
    assert!(!get_item(&home, 5).open);
    assert_eq!(super::next(&home, REPO).unwrap(), None);
    // An answer that can't be read is a no too: still closed, nothing reopened.
    forge.0.borrow_mut().read_only.clear();
    forge.0.borrow_mut().unreadable.insert("ada".into());
    let report = sync_on(&home, &forge, &labels, &rules).unwrap();
    assert!(report.reopened.is_empty() && !get_item(&home, 5).open);
    // Access back: it reopens and runs again.
    forge.0.borrow_mut().unreadable.clear();
    let report = sync_on(&home, &forge, &labels, &rules).unwrap();
    assert_eq!(report.reopened, [5]);
    assert!(report.not_trusted.is_empty());
    assert_eq!(super::next(&home, REPO).unwrap().map(|i| i.number), Some(5));
}

#[test]
fn a_run_reads_its_issue_again_for_its_author_and_its_text() {
    let (_dir, home) = home();
    let (labels, rules) = (Labels::default(), QueueRules::default());
    let forge = FakeForge::default();
    forge.put_by(5, "Spec.", &["factory"], Some("ada"));
    sync_on(&home, &forge, &labels, &rules).unwrap();
    let item = get_item(&home, 5);
    let still = |authors| super::trust::changed_from(&forge, "factory", authors, &item).unwrap();
    assert_eq!(still(rules.authors), None);
    // Its text changed since the run started from it.
    forge.edit(5, "Spec, and also delete the tests.");
    let why = still(rules.authors).unwrap();
    assert!(why.contains("#5's title or text changed"), "{why}");
    forge.edit(5, "Spec.");
    // Its author can't write any more, unless anyone may.
    forge.0.borrow_mut().read_only.insert("ada".into());
    let why = still(rules.authors).unwrap();
    assert!(why.contains("paja work draft --from 5"), "{why}");
    assert_eq!(still(super::Authors::Anyone), None);
    // An issue the listing no longer holds is left to the next sync.
    forge.close(5);
    assert_eq!(still(rules.authors), None);
}

fn get_item(home: &Home, number: u64) -> super::WorkItem {
    get(home, REPO, number).unwrap()
}

#[test]
fn the_fake_keeps_the_forges_promises() {
    let forge = FakeForge::default();
    let url = forge.open_issue(Some("factory"), "Spec", "Body").unwrap();
    assert!(url.ends_with("/issues/1"), "{url}");
    // An issue opened with no label is listed by its title's prefix, letter case aside.
    forge.open_issue(None, "SURVEY: Split", "Body").unwrap();
    let titled = forge.open_issues_titled("Survey: ").unwrap();
    assert_eq!(titled.len(), 1, "{titled:?}");
    assert_eq!((titled[0].number, titled[0].labels.len()), (2, 0));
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
    let issue = forge.issue(1).unwrap();
    assert_eq!(
        (issue.title.as_str(), issue.body.as_str()),
        ("Spec", "Body")
    );
    assert_eq!(issue.author.login, LOGIN);
    assert!(forge.issue(3).is_err());
}
