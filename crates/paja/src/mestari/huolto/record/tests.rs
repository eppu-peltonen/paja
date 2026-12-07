//! The record's rules on events built by hand: no log, no agent.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::compared::{Checked, Same, Verdict};
use super::status::MEASURES_SHOWN;
use super::{decide, replay, written, At, Compared, Decided, Listed, Looked, Record, TOO_BIG};
use crate::events::Event;

fn listed(locus: &str) -> Listed {
    Listed {
        class: "long-function".into(),
        locus: locus.into(),
        summary: format!("{locus} is too long"),
        rule: "6".into(),
    }
}

/// Events as the log holds them, numbered in order.
fn log(kinds_and_data: Vec<(String, Value)>) -> Vec<Event> {
    kinds_and_data
        .into_iter()
        .enumerate()
        .map(|(i, (kind, data))| Event {
            v: 1,
            seq: i as u64 + 1,
            ts_ms: 1000 * (i as u64 + 1),
            kind,
            data,
        })
        .collect()
}

fn pairs(events: &[Event]) -> Vec<(String, Value)> {
    events
        .iter()
        .map(|e| (e.kind.clone(), e.data.clone()))
        .collect()
}

/// `before`, then the events `decided` writes for `acme/app`'s `design` axis at `base`.
fn after(before: &[Event], base: &str, decided: &Decided) -> Vec<Event> {
    let record = replay(before, "acme/app");
    let at = At {
        repo: "acme/app",
        axis: "design",
        base,
    };
    let mut all = pairs(before);
    let new = written(&record, &at, decided, &HashMap::new());
    all.extend(new.into_iter().map(|(k, d)| (k.to_string(), d)));
    log(all)
}

fn compared(same: &[(usize, &str)], checked: &[(&str, Verdict)]) -> Compared {
    Compared {
        same: same
            .iter()
            .map(|(entry, id)| Same {
                entry: *entry,
                id: id.to_string(),
            })
            .collect(),
        checked: checked
            .iter()
            .map(|(id, verdict)| Checked {
                id: id.to_string(),
                verdict: *verdict,
            })
            .collect(),
    }
}

fn open_ids(record: &Record) -> Vec<String> {
    record.open("design").iter().map(|p| p.id.clone()).collect()
}

fn first_run(loci: &[&str]) -> Vec<Event> {
    let all = loci.iter().map(|l| listed(l)).collect();
    after(&[], "b1", &Decided::all_new(all))
}

#[test]
fn a_run_that_repeats_one_drops_one_and_adds_one_records_seen_gone_and_found() {
    let first = first_run(&["a.rs:1", "b.rs:2"]);
    let record = replay(&first, "acme/app");
    assert_eq!(open_ids(&record), ["design-1", "design-2"]);
    assert_eq!(record.open("design")[0].found, "b1");
    // The second look lists a.rs again, worded otherwise, and c.rs; b.rs is checked and gone.
    let now = [listed("a.rs:1 (reworded)"), listed("c.rs:3")];
    let answer = compared(&[(1, "design-1")], &[("design-2", Verdict::Gone)]);
    let decided = decide(&record, "design", &now, &answer).unwrap();
    assert_eq!(decided.new, [listed("c.rs:3")]);
    assert_eq!(decided.seen, ["design-1"]);
    assert_eq!(decided.gone, ["design-2"]);
    let second = after(&first, "b2", &decided);
    let kinds: Vec<&str> = second[2..].iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["huolto.found", "huolto.seen", "huolto.gone"]);
    assert_eq!(
        second[2].data,
        json!({"repo": "acme/app", "axis": "design", "id": "design-3", "class": "long-function",
               "locus": "c.rs:3", "summary": "c.rs:3 is too long", "rule": "6", "base": "b2"})
    );
    assert_eq!(
        second[4].data,
        json!({"repo": "acme/app", "axis": "design", "id": "design-2", "base": "b2"})
    );
    let record = replay(&second, "acme/app");
    assert_eq!(open_ids(&record), ["design-1", "design-3"]);
    let seen = &record.open("design")[0];
    assert_eq!((seen.found.as_str(), seen.seen.as_str()), ("b1", "b2"));
}

#[test]
fn an_open_problem_the_compare_step_didnt_check_stays_open() {
    let record = replay(&first_run(&["a.rs:1"]), "acme/app");
    let decided = decide(&record, "design", &[], &compared(&[], &[])).unwrap();
    assert_eq!(decided, Decided::default());
    let still = compared(&[], &[("design-1", Verdict::StillThere)]);
    let decided = decide(&record, "design", &[], &still).unwrap();
    assert_eq!(decided.seen, ["design-1"]);
    assert!(decided.gone.is_empty());
}

#[test]
fn an_answer_naming_an_unknown_id_or_one_twice_is_refused() {
    let record = replay(&first_run(&["a.rs:1", "b.rs:2"]), "acme/app");
    let now = [listed("a.rs:1"), listed("b.rs:2")];
    let refused = |answer: Compared| decide(&record, "design", &now, &answer).unwrap_err();
    let unknown = refused(compared(&[(1, "design-9")], &[]));
    assert!(
        unknown.contains("`design-9` is no recorded problem"),
        "{unknown}"
    );
    let twice = refused(compared(&[(1, "design-1"), (2, "design-1")], &[]));
    assert!(twice.contains("`design-1` is named twice"), "{twice}");
    let both = refused(compared(&[(1, "design-1")], &[("design-1", Verdict::Gone)]));
    assert!(both.contains("`design-1` is named twice"), "{both}");
    let entry = refused(compared(&[(1, "design-1"), (1, "design-2")], &[]));
    assert!(entry.contains("entry 1 is named twice"), "{entry}");
    let off = refused(compared(&[(3, "design-1")], &[]));
    assert!(off.contains("entry 3 is not on the list"), "{off}");
    let desk = refused(compared(&[], &[("desk-1", Verdict::Gone)]));
    assert!(desk.contains("`desk-1` is no open problem"), "{desk}");
}

#[test]
fn a_closed_problem_found_again_is_reopened_and_never_checked() {
    let first = first_run(&["a.rs:1"]);
    let record = replay(&first, "acme/app");
    let (kind, closed) = record.close("design-1", " not worth it ").unwrap();
    assert_eq!(closed.note, "not worth it");
    let mut events = pairs(&first);
    events.push((kind.to_string(), serde_json::to_value(&closed).unwrap()));
    let closed_log = log(events);
    let record = replay(&closed_log, "acme/app");
    assert!(record.open("design").is_empty());
    assert_eq!(record.closed("design").len(), 1);
    let again = record.close("design-1", "again").unwrap_err();
    assert!(again.contains("closed already"), "{again}");
    let check = compared(&[], &[("design-1", Verdict::Gone)]);
    assert!(decide(&record, "design", &[], &check).is_err());
    let now = [listed("a.rs:1")];
    let found = decide(&record, "design", &now, &compared(&[(1, "design-1")], &[])).unwrap();
    let reopened = replay(&after(&closed_log, "b2", &found), "acme/app");
    assert_eq!(open_ids(&reopened), ["design-1"]);
}

#[test]
fn closing_needs_an_open_problem_and_a_note() {
    let record = replay(&first_run(&["a.rs:1"]), "acme/app");
    let no_note = record.close("design-1", "  ").unwrap_err();
    assert!(
        no_note.contains("paja huolto close design-1 --note"),
        "{no_note}"
    );
    let unknown = record.close("design-7", "why").unwrap_err();
    assert!(
        unknown.contains("acme/app has no Huolto problem `design-7`"),
        "{unknown}"
    );
}

#[test]
fn the_status_has_each_axiss_open_problems_and_measures_newest_last() {
    let ran = |repo: &str, axis: &str, base: &str, measure: Value| {
        json!({"repo": repo, "axis": axis, "base": base, "measure": measure,
               "new": 1, "seen": 0, "gone": 0, "findings": [], "steps": []})
    };
    let mut events: Vec<(String, Value)> = [
        // From before the record: no tally, so no measure.
        json!({"repo": "acme/app", "axis": "design", "base": "b0"}),
        json!({"repo": "acme/app", "axis": "design", "failed": true, "base": "b0"}),
        ran("acme/app", "desk", "b1", json!(0.0)),
        ran("acme/app", "design", "b1", json!(1.0)),
        ran("acme/app", "design", "b2", Value::Null),
        ran("acme/lib", "design", "b1", json!(9.0)),
    ]
    .into_iter()
    .map(|data| ("huolto.ran".to_string(), data))
    .collect();
    let found = first_run(&["a.rs:1"]);
    events.extend(pairs(&found));
    let record = replay(&log(events), "acme/app");
    let status = record.status(None, &[]);
    let axes: Vec<&str> = status.axes.iter().map(|a| a.axis.as_str()).collect();
    assert_eq!(axes, ["desk", "design"]);
    let design = &status.axes[1];
    assert_eq!(design.open.len(), 1);
    let measures: Vec<Option<f64>> = design.measures.iter().map(|m| m.tally.measure).collect();
    assert_eq!(measures, [Some(1.0), None]);
    let json = serde_json::to_value(&status.axes[0]).unwrap();
    assert_eq!(
        json["measures"][0],
        json!({"base": "b1", "ts_ms": 3000, "measure": 0.0, "new": 1, "seen": 0, "gone": 0})
    );
    let only = record.status(Some("docs"), &[]);
    assert!(only.axes[0].open.is_empty() && only.axes[0].measures.is_empty());
    assert!(replay(&found, "acme/lib").status(None, &[]).axes.is_empty());
}

#[test]
fn only_the_last_measures_are_shown() {
    let events = (0..MEASURES_SHOWN + 5)
        .map(|i| {
            let data = json!({"repo": "acme/app", "axis": "design", "base": format!("b{i}"),
                              "measure": i, "new": 0, "seen": 0, "gone": 0});
            ("huolto.ran".to_string(), data)
        })
        .collect();
    let status = replay(&log(events), "acme/app").status(Some("design"), &[]);
    let measures = &status.axes[0].measures;
    assert_eq!(measures.len(), MEASURES_SHOWN);
    assert_eq!(measures[0].base, "b5");
}

#[test]
fn a_look_with_a_too_big_entry_lists_nothing() {
    let mut too_big = listed("**");
    too_big.class = TOO_BIG.into();
    too_big.summary = "4,000 files".into();
    assert_eq!(
        Looked::of(vec![listed("a.rs:1"), too_big]),
        Looked::TooBig {
            why: "4,000 files".into()
        }
    );
    assert_eq!(
        Looked::of(vec![listed("a.rs:1")]),
        Looked::Listed(vec![listed("a.rs:1")])
    );
}

/// `before`, then a run of the `design` axis that filed issue #40 citing `design-1`, and #40
/// landing.
fn fix_landed(before: &[Event]) -> Vec<Event> {
    let mut all = pairs(before);
    all.push((
        "huolto.ran".into(),
        json!({"repo": "acme/app", "axis": "design", "base": "b1", "new": 0,
               "proposals": [{"kind": "fix", "title": "t", "number": 40,
                              "problems": ["design-1"], "issue": {"state": "filed"}}]}),
    ));
    all.push((
        crate::run::EV_LANDED.into(),
        json!({"repo": "acme/app", "number": 40}),
    ));
    log(all)
}

#[test]
fn a_problem_whose_fix_landed_must_be_checked_by_the_compare_step() {
    let events = fix_landed(&first_run(&["a.rs:1"]));
    let record = replay(&events, "acme/app");
    assert_eq!(record.fixed("design").len(), 1);
    let skipped = decide(&record, "design", &[], &compared(&[], &[])).unwrap_err();
    assert!(
        skipped.contains("`design-1` should have been fixed by a change that landed"),
        "{skipped}"
    );
    let still = compared(&[], &[("design-1", Verdict::StillThere)]);
    let decided = decide(&record, "design", &[], &still).unwrap();
    assert_eq!(decided.seen, ["design-1"]);
    let written = after(&events, "b2", &decided);
    let seen = written.last().unwrap();
    assert_eq!(seen.kind, "huolto.seen");
    assert_eq!(seen.data["regressed"], json!(true));
}

#[test]
fn the_run_after_a_fix_landed_frees_its_problems_even_unchecked() {
    let mut all = pairs(&fix_landed(&first_run(&["a.rs:1"])));
    all.push((
        "huolto.ran".into(),
        json!({"repo": "acme/app", "axis": "design", "base": "b2", "new": 0}),
    ));
    let record = replay(&log(all), "acme/app");
    assert!(record.fixed("design").is_empty());
    let proposable = record.proposable("design", &HashSet::new());
    let ids: Vec<&str> = proposable.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["design-1"]);
}

#[test]
fn the_status_lists_the_declared_axes_first_and_each_problems_pending_issue() {
    let mut all = pairs(&first_run(&["a.rs:1", "b.rs:2"]));
    all.push((
        "huolto.ran".into(),
        json!({"repo": "acme/app", "axis": "design", "base": "b1", "new": 2,
               "proposals": [{"kind": "fix", "title": "t", "number": 40,
                              "problems": ["design-2"], "issue": {"state": "filed"}}]}),
    ));
    let record = replay(&log(all.clone()), "acme/app");
    let declared = ["desk".to_string()];
    let status = record.status(None, &declared);
    let axes: Vec<&str> = status.axes.iter().map(|a| a.axis.as_str()).collect();
    assert_eq!(axes, ["desk", "design"], "declared first, then recorded");
    assert!(status.axes[0].open.is_empty() && status.axes[0].measures.is_empty());
    let design = &status.axes[1];
    let issues: Vec<Option<u64>> = design.open.iter().map(|p| p.issue).collect();
    assert_eq!(issues, [None, Some(40)]);
    assert_eq!(
        design.open[0].found_ms, 1000,
        "when its huolto.found was written"
    );
    let json = serde_json::to_value(&design.open[1]).unwrap();
    assert_eq!(
        (
            &json["id"],
            &json["locus"],
            &json["issue"],
            &json["found_ms"]
        ),
        (
            &json!("design-2"),
            &json!("b.rs:2"),
            &json!(40),
            &json!(2000)
        )
    );
    let declared = ["design".to_string(), "desk".to_string()];
    let status = record.status(None, &declared);
    let axes: Vec<&str> = status.axes.iter().map(|a| a.axis.as_str()).collect();
    assert_eq!(
        axes,
        ["design", "desk"],
        "each axis once, in the file's order"
    );
    // Once the proposal's item lands, no pending proposal cites the problem.
    all.push((
        crate::run::EV_LANDED.into(),
        json!({"repo": "acme/app", "number": 40}),
    ));
    let landed = replay(&log(all), "acme/app").status(Some("design"), &[]);
    assert!(landed.axes[0].open.iter().all(|p| p.issue.is_none()));
}
