use super::*;

fn plan_for(stacks: &[Stack], paja: bool, files: &BTreeMap<String, Option<String>>) -> Vec<Change> {
    plan(
        &There {
            stacks,
            paja,
            files,
        },
        "1.0.0",
    )
    .unwrap()
}

fn written(changes: &[Change]) -> BTreeMap<String, Option<String>> {
    changes
        .iter()
        .map(|c| (c.path.clone(), Some(c.text.clone())))
        .collect()
}

#[test]
fn a_bare_repository_gets_the_whole_set_up_and_a_second_plan_is_empty() {
    let changes = plan_for(&[], false, &BTreeMap::new());
    let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    for file in File::ALL {
        assert!(
            paths.contains(&file.path_in(Folder::Leima).as_str()),
            "{paths:?}"
        );
    }
    for path in [settings::PATH, workflow::PATH, "CLAUDE.md"] {
        assert!(paths.contains(&path), "{paths:?}");
    }
    // Each file of the standard and the workflow says first what reads it.
    for change in changes.iter().filter(|c| c.path != settings::PATH) {
        if change.path != "CLAUDE.md" {
            assert!(change.text.starts_with("# "), "{}", change.path);
        }
    }
    assert!(plan_for(&[], false, &written(&changes)).is_empty());
}

#[test]
fn a_standard_in_paja_is_left_and_the_agents_file_gets_the_section() {
    let mut files = BTreeMap::new();
    files.insert("AGENTS.md".to_string(), Some("# Agents\n".to_string()));
    let changes = plan_for(&[], true, &files);
    let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, [workflow::PATH, settings::PATH, "AGENTS.md"]);
    assert_eq!(changes[2].how, How::Merged);
}

#[test]
fn the_report_names_what_was_written_and_what_comes_next() {
    let report = Report {
        branch: BRANCH.into(),
        folder: Folder::Leima,
        stacks: Vec::new(),
        written: vec![Written {
            path: settings::PATH.into(),
            how: How::Merged,
        }],
        next: next_steps(BRANCH, true, Folder::Leima, false),
    };
    let text = describe(&report);
    assert!(text.contains("added to .claude/settings.json"), "{text}");
    assert!(text.contains("fill in the commands"), "{text}");
    assert!(text.contains("leima doctor"), "{text}");
}
