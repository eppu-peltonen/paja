use serde_json::{json, Value};

use super::super::{format_utc, parse_utc};
use super::*;
use crate::forge::fake::FakeForge;
use crate::forge::Author;

/// A comment as the forge gives it: `body` by `author`.
fn comment(body: &str, author: Option<&str>) -> Comment {
    Comment {
        body: body.into(),
        url: "https://example.com/acme/app/issues/5#issuecomment-9".into(),
        author: author.map(|login| Author {
            login: login.into(),
        }),
        by_viewer: false,
    }
}

/// The claims that count in `view`, with every author able to write.
fn counted(view: &View) -> Vec<ClaimComment> {
    claims(view, &Writers::of(&FakeForge::default())).counted
}

#[test]
fn a_claim_counts_only_when_its_author_can_write() {
    let claim = claim_text("ab12", 1_785_000_000);
    match judge(&comment(&claim, Some("writer")), true) {
        Judged::Counts(c) => assert_eq!(c.factory, "ab12"),
        other => panic!("{other:?}"),
    }
    // A non-writer's claim and one by a deleted account hold nothing.
    assert!(matches!(
        judge(&comment(&claim, Some("anyone")), false),
        Judged::Ignored
    ));
    assert!(matches!(
        judge(&comment(&claim, None), true),
        Judged::Ignored
    ));
    assert!(matches!(
        judge(&comment(&claim, Some("")), true),
        Judged::Ignored
    ));
    // A comment that isn't a claim is no claim, whoever wrote it.
    assert!(matches!(
        judge(&comment("Thanks!", Some("anyone")), false),
        Judged::NotAClaim
    ));
}

#[test]
fn an_issues_claims_ask_once_per_author_and_list_the_ignored() {
    let forge = FakeForge::default();
    forge.0.borrow_mut().read_only.insert("mallory".into());
    let far = "Claimed by factory evil at 2020-01-01T00:00:00Z; stale after 2999-01-01T00:00:00Z";
    let view = View {
        labels: Vec::new(),
        comments: vec![
            comment(far, Some("mallory")),
            comment(&claim_text("ab12", 1_785_000_000), Some("writer")),
            comment(far, Some("mallory")),
            comment("Not a claim", Some("someone")),
        ],
    };
    let writers = Writers::of(&forge);
    let read = claims(&view, &writers);
    assert_eq!(read.counted.len(), 1);
    assert_eq!(read.counted[0].factory, "ab12");
    assert_eq!(read.ignored.len(), 2);
    claims(&view, &writers);
    // Only claims' authors are asked about, each once.
    assert_eq!(forge.0.borrow().asked, ["mallory", "writer"]);
}

#[test]
fn the_holder_is_the_race_winner_not_a_loser_left_behind() {
    let labels = Labels::default();
    let comment = |factory: &str, stale: &str, id: u64| {
        json!({
            "body": format!("Claimed by factory {factory} at 2020-01-01T00:00:00Z; stale after {stale}"),
            "url": format!("https://example.com/acme/app/issues/5#issuecomment-{id}"),
            "author": {"login": "writer"},
        })
    };
    let view = |comments: Value| -> View {
        serde_json::from_value(json!({
            "labels": [{"name": labels.claimed()}],
            "comments": comments,
        }))
        .unwrap()
    };
    let now = 1_785_000_000;
    let holds = |view: &View| holder(view, &labels, &counted(view), now).unwrap();
    // A stale claim, the winner, then a loser whose comment couldn't be deleted.
    let raced = view(json!([
        comment("old", "2020-01-02T00:00:00Z", 1),
        comment("winner", "2999-01-01T00:00:00Z", 2),
        comment("loser", "2999-01-01T00:00:00Z", 3),
    ]));
    assert_eq!(holds(&raced).factory, "winner");
    // With every claim stale, the latest still names who held it last.
    let stale = view(json!([
        comment("a", "2020-01-02T00:00:00Z", 1),
        comment("b", "2020-01-03T00:00:00Z", 2),
    ]));
    assert_eq!(holds(&stale).factory, "b");
}

#[test]
fn a_waiting_or_escalated_item_keeps_its_claim_however_old() {
    let labels = Labels::default();
    let view = |extra: &str| -> View {
        serde_json::from_value(json!({
            "labels": [{"name": labels.claimed()}, {"name": extra}],
            "comments": [{
                "body": "Claimed by factory a at 2020-01-01T00:00:00Z; stale after 2020-01-02T00:00:00Z",
                "url": "https://example.com/acme/app/issues/5#issuecomment-1",
                "author": {"login": "writer"},
            }],
        }))
        .unwrap()
    };
    let holds = |view: &View| holder(view, &labels, &counted(view), 1_785_000_000).unwrap();
    for parked in [labels.waiting(), labels.needs_answer.clone()] {
        assert_eq!(holds(&view(&parked)).stale_after, None);
    }
    let plain = holds(&view("bug"));
    assert_eq!(plain.stale_after.as_deref(), Some("2020-01-02T00:00:00Z"));
}

#[test]
fn claim_times_round_trip_and_claim_comments_read_back() {
    for secs in [0, 951_782_400, 1_785_000_123, 4_102_444_799] {
        assert_eq!(parse_utc(&format_utc(secs)), Some(secs), "{secs}");
    }
    assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(parse_utc("2026-13-01T00:00:00Z"), None);
    assert_eq!(parse_utc("yesterday"), None);
    let text = claim_text("0a1b2c3d4e5f6071", 1_785_000_000);
    let url = "https://github.com/a/b/issues/5#issuecomment-4242";
    let claim = parse_claim_comment(&text, url).unwrap();
    assert_eq!(claim.factory, "0a1b2c3d4e5f6071");
    assert_eq!(claim.id, Some(4242));
    assert!(!claim.is_stale(1_785_000_000 + CLAIM_SECS - 1));
    assert!(claim.is_stale(1_785_000_000 + CLAIM_SECS));
    assert!(parse_claim_comment("Claimed by someone", url).is_none());
    assert!(parse_claim_comment("hello", url).is_none());
    assert!(parse_claim_comment(
        "Claimed by robot ab12 at 2020-01-01T00:00:00Z; stale after 2020-01-02T00:00:00Z",
        url
    )
    .is_none());
}

#[test]
fn a_claim_in_the_old_wording_or_the_new_is_a_claim() {
    let url = "https://github.com/a/b/issues/5#issuecomment-7";
    // `runner` is how older releases (and this one, see CLAIM_WORD) word a claim.
    for word in ["factory", "runner"] {
        let body = format!(
            "Claimed by {word} ab12 at 2020-01-01T00:00:00Z; stale after 2999-01-01T00:00:00Z"
        );
        let claim = parse_claim_comment(&body, url).unwrap();
        assert_eq!(claim.factory, "ab12", "{word}");
        assert_eq!(claim.stale_after, "2999-01-01T00:00:00Z", "{word}");
    }
    // This release posts the word older releases read, so their homes see its claims.
    assert!(claim_text("ab12", 0).starts_with(&format!("Claimed by {CLAIM_WORD} ab12 at ")));
    assert!(CLAIM_WORDS.contains(&CLAIM_WORD));
}

/// Factory `factory`'s claim, posted at 1_785_000_000 as comment `id`.
fn claim(factory: &str, id: u64) -> ClaimComment {
    let url = format!("https://github.com/a/b/issues/5#issuecomment-{id}");
    parse_claim_comment(&claim_text(factory, 1_785_000_000), &url).unwrap()
}

#[test]
fn freeing_deletes_every_live_claim_or_only_this_factories() {
    let live = [claim("bbbb", 1), claim("aaaa", 2), claim("cccc", 3)];
    // The person put the item back: every claim goes, and nothing stays.
    assert_eq!(to_free(&live, None, false), (vec![1, 2, 3], None));
    // A run gives back its own: factory bbbb's earlier claim stays, and with it the label;
    // cccc's later one lost the race to aaaa and goes with it.
    let (delete, stays) = to_free(&live, Some("aaaa"), false);
    assert_eq!(delete, vec![2, 3]);
    assert_eq!(stays.unwrap().factory, "bbbb");
    // With no earlier claim, nothing stays and the label comes off too.
    let (delete, stays) = to_free(&live[1..], Some("aaaa"), false);
    assert_eq!((delete, stays), (vec![2, 3], None));
    // A factory with no live claim of its own deletes nothing; the race's winner holds.
    let (delete, stays) = to_free(&live, Some("dddd"), false);
    assert!(delete.is_empty());
    assert_eq!(stays.unwrap().factory, "bbbb");
    // Two claims ahead of this factory's (cccc lost to bbbb, its comment left behind): the
    // earlier one holds the item.
    let raced = [claim("bbbb", 1), claim("cccc", 2), claim("aaaa", 3)];
    let (delete, stays) = to_free(&raced, Some("aaaa"), false);
    assert_eq!(delete, vec![3]);
    assert_eq!(stays.unwrap().factory, "bbbb");
    // An escalated item's claim stays with no stale time, as a sync records it.
    let (_, stays) = to_free(&raced, Some("aaaa"), true);
    assert_eq!(stays.unwrap().stale_after, None);
}

#[test]
fn a_race_is_won_only_by_a_live_own_comment_that_comes_first() {
    let now = 1_785_000_001;
    let mine = [claim("aaaa", 2)];
    assert_eq!(race_result(&mine, "aaaa", Some(2), now), Race::Won);
    // Without the comment's id (gh printed no URL) it is found by factory.
    assert_eq!(race_result(&mine, "aaaa", None, now), Race::Won);
    let lost = [claim("bbbb", 1), claim("aaaa", 2)];
    match race_result(&lost, "aaaa", Some(2), now) {
        Race::LostTo(c) => assert_eq!(c.factory, "bbbb"),
        other => panic!("{other:?}"),
    }
    // A factory giving the item back deleted this one's comment as a later claim: no win.
    assert_eq!(race_result(&[], "aaaa", Some(2), now), Race::Gone);
    assert_eq!(
        race_result(&[claim("aaaa", 1)], "aaaa", Some(2), now),
        Race::Gone
    );
    // This factory's own comment, gone stale, wins nothing.
    assert_eq!(
        race_result(&mine, "aaaa", Some(2), now + CLAIM_SECS),
        Race::Gone
    );
}

#[test]
fn taking_back_a_claim_keeps_only_an_earlier_factories_label() {
    let now = 1_785_000_001;
    let earlier = [claim("bbbb", 1), claim("aaaa", 2)];
    assert!(label_is_another_factories(&earlier, "aaaa", Some(2), now));
    // A later claim lost the race to this factory's comment.
    let later = [claim("aaaa", 2), claim("cccc", 3)];
    assert!(!label_is_another_factories(&later, "aaaa", Some(2), now));
    // With no comment of its own to order against, any other live claim keeps the label.
    assert!(label_is_another_factories(&later, "aaaa", None, now));
    // A stale claim holds nothing.
    assert!(!label_is_another_factories(
        &earlier,
        "aaaa",
        Some(2),
        now + CLAIM_SECS
    ));
    assert!(!label_is_another_factories(
        &[claim("aaaa", 2)],
        "aaaa",
        None,
        now
    ));
}
