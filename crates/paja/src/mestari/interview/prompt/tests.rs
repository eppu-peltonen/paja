use serde_json::json;

use super::{plan, plan_prompt, plan_schema, revise_prompt};
use crate::events::{Event, EVENT_VERSION};
use crate::mestari::interview::plan::ItemKind;
use crate::mestari::interview::tree::{Tree, EV_STARTED};

fn tree() -> Tree {
    let started = json!({"name": "app", "dir": "/work/app", "about": "A game", "spec": null,
        "prefer": []});
    let event = Event {
        v: EVENT_VERSION,
        seq: 1,
        ts_ms: 1,
        kind: EV_STARTED.to_string(),
        data: started,
    };
    Tree::named(&[event], "app").unwrap()
}

#[test]
fn with_a_spec_the_plan_prompt_lists_its_parts_and_a_plan_sent_back_lists_the_missing_ones() {
    let mut tree = tree();
    assert!(plan_prompt(&tree).contains("Leave `coverage` empty."));
    tree.started.spec = Some(crate::mestari::interview::tree::Spec {
        file: "spec.md".into(),
        text: "# Game\n\n| Phase | Does |\n| --- | --- |\n| <Wrap> | Keeps rain out |\n".into(),
    });
    let text = plan_prompt(&tree);
    assert!(
        text.contains("<parts>\n- part: Game\n- part: ‹Wrap› (under: Game)\n</parts>"),
        "{text}"
    );
    assert!(
        plan_schema()["required"]
            .as_array()
            .unwrap()
            .contains(&json!("coverage")),
        "coverage is asked for"
    );
    let answer = |coverage: serde_json::Value| {
        plan(
            &tree,
            serde_json::from_value(json!({
                "summary": "S", "users": "U", "stories": [], "out_of_scope": [],
                "stacks": ["rust"], "technical": [], "coverage": coverage,
                "milestones": [{"title": "M", "goal": "G", "items": [
                    {"title": "A", "body": "B", "depends_on": [], "kind": "build"},
                    {"title": "B", "body": "B", "depends_on": [], "kind": "build"}
                ]}]
            }))
            .unwrap(),
        )
        .unwrap()
    };
    let (made, gaps) = answer(json!([{"part": "Game", "where": "1.1"}]));
    assert_eq!(made.not_covered, ["<Wrap>"]);
    let again = super::cover_prompt(&text, &gaps);
    assert!(
        again.starts_with(
            "PAJA-INTERVIEW-COVER. Your answer to the task below was sent back: its \
             `coverage` gives these parts of the spec no place.\n- \"‹Wrap›\": no entry"
        ) && again.ends_with(&text),
        "{again}"
    );
    let (made, gaps) = answer(json!([
        {"part": "Game", "where": "1.1"}, {"part": "<Wrap>", "where": "1.2"}
    ]));
    assert!(gaps.is_empty() && made.coverage.len() == 2, "{gaps:?}");
}

#[test]
fn the_plan_prompt_asks_for_exact_pass_bars_real_dependencies_and_the_rules() {
    let text = plan_prompt(&tree());
    for says in [
        "Every \"Done when\" line states its inputs and the number or exact observable \
         result that passes: a tolerance, a count, a value.",
        "Where the spec leaves a value open (\"the expected ratio\", \"within the stated \
         tolerance\", \"a set of\"), decide it and say that the plan decided it. Every such \
         value is yours to decide, never a question for the person.",
        "An item depends on an earlier one only when it uses something that item makes; \
         items that only share a milestone don't depend on each other.",
        "In `rules` give the constraints from the spec and the decisions that every change \
         must keep",
    ] {
        assert!(text.contains(says), "{says:?} not in {text}");
    }
    let item = &plan_schema()["properties"]["milestones"]["items"]["properties"]["items"]["items"];
    for field in ["build", "done_when", "spec"] {
        assert!(
            item["required"].as_array().unwrap().contains(&json!(field)),
            "{field}"
        );
    }
    assert!(plan_schema()["required"]
        .as_array()
        .unwrap()
        .contains(&json!("rules")));
}

#[test]
fn a_plan_keeps_its_rules_and_items_name_only_the_specs_headings() {
    let mut tree = tree();
    tree.started.spec = Some(crate::mestari::interview::tree::Spec {
        file: "spec.md".into(),
        text: "# Solver\n\n## 10.4 Checks per member\n".into(),
    });
    let answer = |spec: serde_json::Value| {
        plan(
            &tree,
            serde_json::from_value(json!({
                "summary": "S", "users": "U", "stories": [], "out_of_scope": [],
                "stacks": ["rust"], "technical": [], "coverage": [],
                "rules": ["Never copy\nbuilding-code tables.", " "],
                "milestones": [{"title": "M", "goal": "G", "items": [
                    {"title": "A", "build": "B", "done_when": ["12 mm", ""], "spec": spec,
                     "depends_on": [], "kind": "build"},
                    {"title": "B", "build": "B", "done_when": [], "spec": [],
                     "depends_on": [], "kind": "build"}
                ]}]
            }))
            .unwrap(),
        )
        .map(|(plan, _)| plan)
    };
    let made = answer(json!(["10.4 checks per member"])).unwrap();
    assert_eq!(made.rules, ["Never copy building-code tables."]);
    let item = &made.milestones[0].items[0];
    assert_eq!(item.spec, ["10.4 Checks per member"]);
    assert_eq!(item.done_when, ["12 mm"]);
    let err = answer(json!(["11 Loads"])).unwrap_err().to_string();
    assert!(
        err.contains("item 1.1 of the plan names the spec heading \"11 Loads\""),
        "{err}"
    );
}

#[test]
fn the_plan_prompt_keeps_to_build_items_only_what_checks_confirm() {
    let tree = tree();
    let text = plan_prompt(&tree);
    assert!(
        text.contains(
            "every line of its \"Done when\" is something the repository's own checks \
             (`.paja/checks`, run in the sandbox) or a reviewer reading the diff can confirm"
        ) && text.contains(
            "A playtest, a judgement of taste, an account, a store, a licence or a payment \
             is never in a build item's \"Done when\": it is a `person` item"
        ) && text.contains(
            "(a game engine's editor, a licensed tool, a device) gets a `person` item first \
             that asks how it will be built and checked"
        ),
        "{text}"
    );
    let item = &plan_schema()["properties"]["milestones"]["items"]["properties"]["items"]["items"];
    assert_eq!(
        item["properties"]["kind"]["enum"],
        json!(["build", "person"])
    );
    assert!(item["required"]
        .as_array()
        .unwrap()
        .contains(&json!("kind")));
    // Each item keeps its kind, and the revision prompt carries the same rule.
    let made = plan(
        &tree,
        serde_json::from_value(json!({
            "summary": "S", "users": "U", "stories": [], "out_of_scope": [],
            "stacks": ["rust"], "technical": [],
            "milestones": [{"title": "M", "goal": "G", "items": [
                {"title": "Pick a store", "body": "B", "depends_on": [], "kind": "person"},
                {"title": "Sell", "body": "B", "depends_on": ["1.1"], "kind": "build"}
            ]}]
        }))
        .unwrap(),
    )
    .unwrap()
    .0;
    let kinds: Vec<ItemKind> = made.milestones[0].items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [ItemKind::Person, ItemKind::Build]);
    let revise = revise_prompt(&tree, &made);
    assert!(
        revise.contains("a reviewer reading the diff can confirm"),
        "{revise}"
    );
}
