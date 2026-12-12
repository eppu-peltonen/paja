use serde_json::json;

use super::{cover, parts, Entry, Gap, Part};
use crate::mestari::interview::plan::{Place, Plan};

fn part(text: &str, under: Option<&str>) -> Part {
    Part {
        text: text.to_string(),
        under: under.map(str::to_string),
    }
}

const SPEC: &str = "# House builder\n\
\n\
A game about building a house.\n\
\n\
## Phases\n\
\n\
| Phase | What the player does |\n\
| ----- | :------------------: |\n\
| Foundation | Pours concrete |\n\
| **Weather shell** | Wrap, roofing, flashing |\n\
\n\
Text after the table | with a pipe, not a row.\n\
\n\
```md\n\
## Not a heading\n\
| Not | a row |\n\
| --- | --- |\n\
| Code | here |\n\
```\n\
\n\
### Tools ###\n\
\n\
Tool | Use\n\
--- | ---\n\
Level | Checks flat\n\
| | empty first cell |\n\
\n\
##### Too deep\n\
#Not a heading either\n\
## Phases\n";

#[test]
fn the_parts_are_the_headings_and_each_table_rows_first_cell_under_its_heading() {
    assert_eq!(
        parts(SPEC),
        [
            part("House builder", None),
            part("Phases", Some("House builder")),
            part("Foundation", Some("Phases")),
            part("**Weather shell**", Some("Phases")),
            part("Tools", Some("Phases")),
            part("Level", Some("Tools")),
        ]
    );
}

#[test]
fn a_header_row_or_fenced_code_is_no_part() {
    let found = parts(SPEC);
    let texts: Vec<&str> = found.iter().map(|p| p.text.as_str()).collect();
    for left in [
        "Phase",
        "Tool",
        "Not a heading",
        "Not",
        "Code",
        "Too deep",
        "#Not a heading either",
    ] {
        assert!(!texts.contains(&left), "{left}: {texts:?}");
    }
    // A fence of tildes closes only on tildes, at least as many.
    let tilde = "~~~~\n# In code\n~~~\n# Still code\n~~~~\n# Out\n";
    assert_eq!(parts(tilde), [part("Out", None)]);
}

fn plan(out_of_scope: &[&str]) -> Plan {
    serde_json::from_value(json!({
        "summary": "S", "users": "U", "stories": [], "decisions": [], "stacks": ["rust"],
        "out_of_scope": out_of_scope,
        "milestones": [{"title": "M", "goal": "G", "items": [
            {"title": "Pour", "body": "B", "depends_on": []},
            {"title": "Wrap", "body": "B", "depends_on": []}
        ]}]
    }))
    .unwrap()
}

fn entries(map: &[(&str, &str)]) -> Vec<Entry> {
    let map: Vec<_> = map
        .iter()
        .map(|(part, place)| json!({"part": part, "where": place}))
        .collect();
    serde_json::from_value(json!(map)).unwrap()
}

#[test]
fn a_map_that_leaves_a_part_out_names_it() {
    let parts = [
        part("Foundation", Some("Phases")),
        part("**Weather shell**", Some("Phases")),
        part("Pitch", None),
    ];
    let (made, gaps) = cover(
        plan(&[]),
        &parts,
        &entries(&[("foundation", "1.1"), ("Pitch:", "not built: a pitch")]),
    );
    assert_eq!(gaps, [Gap::Left("**Weather shell**".to_string())]);
    assert_eq!(made.not_covered, ["**Weather shell**"]);
    let places: Vec<(&str, &Place)> = made
        .coverage
        .iter()
        .map(|c| (c.part.as_str(), &c.place))
        .collect();
    assert_eq!(
        places,
        [
            ("Foundation", &Place::Item("1.1".parse().unwrap())),
            ("Pitch", &Place::NotBuilt("a pitch".to_string()))
        ]
    );
    // Covered, emphasis aside, it leaves no gap.
    let (made, gaps) = cover(
        plan(&[]),
        &parts,
        &entries(&[
            ("Foundation", "1.1"),
            ("Weather shell", "1.2"),
            ("Pitch", "not built: a pitch"),
        ]),
    );
    assert!(gaps.is_empty() && made.not_covered.is_empty(), "{gaps:?}");
    assert_eq!(made.coverage.len(), 3);
}

#[test]
fn a_map_that_names_an_item_the_plan_lacks_is_refused() {
    let parts = [part("Foundation", None), part("Roof", None)];
    let (made, gaps) = cover(
        plan(&[]),
        &parts,
        &entries(&[("Foundation", "3.4"), ("Roof", "later")]),
    );
    assert_eq!(
        gaps,
        [
            Gap::Nowhere {
                part: "Foundation".to_string(),
                said: "3.4".to_string()
            },
            Gap::Nowhere {
                part: "Roof".to_string(),
                said: "later".to_string()
            }
        ]
    );
    assert!(made.coverage.is_empty());
    assert_eq!(made.not_covered, ["Foundation", "Roof"]);
    let said = gaps[0].to_string();
    assert!(
        said.contains("\"Foundation\"") && said.contains("\"3.4\""),
        "{said}"
    );
    assert!(
        cover(plan(&[]), &parts, &entries(&[("Roof", "not built:")]))
            .1
            .len()
            == 2
    );
}

#[test]
fn a_part_out_of_scope_is_named_in_out_of_scope() {
    let parts = [part("Multiplayer", None), part("Trading", None)];
    let (made, gaps) = cover(
        plan(&["Multiplayer of any kind"]),
        &parts,
        &entries(&[("Multiplayer", "Out of scope"), ("Trading", "out of scope")]),
    );
    assert!(gaps.is_empty(), "{gaps:?}");
    assert_eq!(made.out_of_scope, ["Multiplayer of any kind", "Trading"]);
    // The map reads back from the log as it was written.
    let again: Plan = serde_json::from_value(serde_json::to_value(&made).unwrap()).unwrap();
    assert_eq!(again, made);
    let written = serde_json::to_value(&made).unwrap();
    assert_eq!(
        written["coverage"][0],
        json!({"part": "Multiplayer", "where": "out of scope"})
    );
}
