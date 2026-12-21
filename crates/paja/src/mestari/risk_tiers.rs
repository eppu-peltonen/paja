//! Every source file is placed in a risk tier on purpose: in `.leima/high-risk`, or in the list
//! here of the files reviewed at standard risk. High risk itself, so the list can't grow at
//! standard risk. Every safety boundary entry (`.leima/boundary`) names a path that exists and is
//! high risk. And `is_high_risk` places the files Paja's own safety rests on as high risk.

use leima::kaava::is_high_risk;

#[test]
fn every_source_file_is_high_risk_or_reviewed_as_standard_risk_on_purpose() {
    // A new module has to be placed in `.leima/high-risk` or in this list, so it can't land
    // at standard risk by being forgotten.
    // Paths are relative to `crates/paja/src`, and every directory under it and under
    // `crates/leima/src` is read; every file of Leima is high risk.
    const STANDARD: &[&str] = &[
        // Old names read as new ones, and old JSON keys printed beside new ones; no state.
        "events/compat.rs",
        // The `repo.*` events' types, and renames read where the log is read, after
        // `compat.rs`: changes the name an event's `repo` (and a tamper stop's `work_repo`)
        // reads as, never which events exist or a path. Every change that wires it in touches
        // `events.rs`, which is high risk.
        "events/repos.rs",
        // Terminal text of reports that `--json` prints in full; decides nothing.
        "describe.rs",
        "home.rs",
        "init.rs",
        // The `CLAUDE.md` section, the built-in stack table and the `.paja/structure` that
        // `paja init` proposes for another repository in a pull request.
        "init/claude.rs",
        "init/shape.rs",
        "init/table.rs",
        // Checks the init agent proposes for another repository, kept only when files back
        // them; this repository's own `.leima/` and `.paja/` are high risk.
        "init/detect.rs",
        // Moved out of `init.rs`: the pull request `paja init` opens on another repository, from
        // `paja/init`, never its default branch.
        "init/pull_request.rs",
        // Pushes a local project's branch to the empty repository the person created for it,
        // and creates its labels; not a landing.
        "init/connect.rs",
        // Files a made project's first milestone, through `interview/milestones.rs`, on the
        // repository `connect.rs` just connected; redacted, and recorded so none is filed twice.
        "init/first_issues.rs",
        // Checks a new project's name and folder, then starts its interview in `mestari`.
        "init/project.rs",
        // Makes a planned project as `scaffold.rs` makes a new one, with its plan's files;
        // nothing reaches GitHub.
        "init/make.rs",
        // What a plan adds to the init agent's prompts: text only, no program it may run.
        "init/planned.rs",
        // `paja init --new` without `--stack` on a terminal: the interview's steps on stdin.
        "init/terminal.rs",
        // What `paja init` found and did, and its text; moved out of `init.rs`.
        "init/report.rs",
        // Commits the first commit of a brand-new local project; nothing reaches GitHub.
        "init/scaffold.rs",
        "jono.rs",
        // Claim comments moved out of `jono.rs`: their wording, which count (a writer's only)
        // and the race's rules, and their tests.
        "jono/claims.rs",
        "jono/claims/tests.rs",
        // `Depends on` lines, moved out of `jono.rs`, and what waiting items are told; asks the
        // forge only through the `Forge` trait.
        "jono/deps.rs",
        // The `work.*` events' types and the queue's fold over them, and their tests.
        "jono/events.rs",
        "jono/events/tests.rs",
        // Jono's tests' in-memory forge; built only under `cfg(test)`.
        "jono/fake_forge.rs",
        "jono/queue.rs",
        "jono/queue/tests.rs",
        "jono/replay_tests.rs",
        // The repositories Paja knows: checkouts, renames (read in `events.rs`) and removals,
        // and their tests; asks the forge only through the `Forge` trait.
        "jono/repos.rs",
        "jono/repos/tests.rs",
        // `.paja/queue`'s rules, read from the default branch; the queue's order is `jono.rs`'s.
        "jono/rules.rs",
        // Whose labelled issues are work, as `claims.rs` judges whose claims count; asks the
        // forge only through the `Forge` trait.
        "jono/trust.rs",
        "kaava.rs",
        // `paja factory`, moved out of `main.rs`: parses its subcommands and prints what the
        // core returns, as the matching tools in `mcp.rs` do; the work is `mestari`'s.
        "main/factory.rs",
        "mcp.rs",
        "mcp/args.rs",
        // Huolto's tools, as `mcp.rs` holds the rest; the work is `mestari`'s.
        "mcp/huolto.rs",
        // A new project's tools, as `mcp.rs` holds the rest; the work is `init`'s and `mestari`'s.
        "mcp/project.rs",
        // The repositories' tools, as `mcp.rs` holds the rest; the work is `jono`'s.
        "mcp/repos.rs",
        // Reads the log only: the board Desk and `paja factory board` show.
        "mestari/board.rs",
        // The board's feed, moved out of `board.rs`; reads the log only.
        "mestari/board/feed.rs",
        // The board's stage tests, moved out of `board.rs`.
        "mestari/board/stage_tests.rs",
        "mestari/builder.rs",
        "mestari/follow_ups.rs",
        // Which of triage and the survey an idle pass runs; each runs in its own module.
        "mestari/idle.rs",
        // A new project's planning interview: its agent has no tools and no repository, and
        // what it answers is checked and recorded; nothing lands, nothing reaches GitHub.
        // `filing.rs` reads and records which of the plan's items were filed; `milestones.rs`
        // files a milestone's items through the `Forge` trait; `plan.rs` is the plan's shape;
        // `coverage.rs` finds the spec's parts and checks the plan covers them; `spec_links.rs` is
        // how its items name the spec's headings; `write.rs` is the plan agent's step.
        "mestari/interview.rs",
        "mestari/interview/answers.rs",
        "mestari/interview/coverage.rs",
        "mestari/interview/coverage/tests.rs",
        "mestari/interview/filing.rs",
        "mestari/interview/make.rs",
        "mestari/interview/milestones.rs",
        "mestari/interview/plan.rs",
        "mestari/interview/prompt.rs",
        "mestari/interview/prompt/tests.rs",
        "mestari/interview/replay_tests.rs",
        "mestari/interview/spec_links.rs",
        "mestari/interview/tests.rs",
        "mestari/interview/tree.rs",
        "mestari/interview/write.rs",
        "mestari/live.rs",
        // Files a made project's next milestone after a run's sync, with the work issue that
        // records it in its `docs/plan.md`, through the `Forge` trait; lands nothing itself.
        "mestari/sync/next_milestone.rs",
        "mestari/pool.rs",
        // The pool's admission choice: which items to admit and plan, from data alone.
        "mestari/pool/admit.rs",
        "mestari/pool/disk.rs",
        "mestari/pool/elsewhere.rs",
        // `paja factory status` and `check-usage` as text, moved out of `pool.rs`; renders data
        // only.
        "mestari/pool/text.rs",
        "mestari/pool/why.rs",
        // The `pool.*` events' types, read and written as `pool.rs` and `plan.rs` did by key; the
        // log's own format is `events.rs`'s. With their tests.
        "mestari/pool_events.rs",
        "mestari/pool_events/tests.rs",
        "mestari/pool/replay_tests.rs",
        "mestari/run_replay_tests.rs",
        // Records the problems agents report and tells Posti; changes no verdict.
        "mestari/problems.rs",
        "mestari/problems/tests.rs",
        // Tests of `plan.rs` and `triage.rs`, moved out of them to make room; the code they
        // test stays in its high-risk file.
        "mestari/plan/tests.rs",
        "mestari/triage/tests.rs",
        "mestari/triage/tests/pass.rs",
        // Vasara's round tests, moved out of `round_tests.rs` to make room; the code they test,
        // `vasara` in `mod.rs`, stays high risk.
        "mestari/round_tests/disk.rs",
        "mestari/round_tests/vasara.rs",
        "mestari/progress.rs",
        "mestari/ready.rs",
        "mestari/ready/claude.rs",
        // Left-over environments, moved out of `ready.rs`; warns, changes nothing.
        "mestari/ready/environments.rs",
        "mestari/ready/fetch.rs",
        "mestari/ready/label.rs",
        // Warns about a problem reported again; reads the log only.
        "mestari/ready/problems.rs",
        // Reads the forge's branch and tag rules for `paja run --check`; warns, changes nothing.
        "mestari/ready/protection.rs",
        "mestari/ready/protection/tags.rs",
        // Reports where a run would put agents and checks; the choice itself is `sandbox`'s.
        "mestari/ready/sandbox.rs",
        "mestari/ready/vasara.rs",
        // Its tests: that `paja run --check` reports what `leima doctor` decides (Leima's
        // judgement is high risk); they decide nothing.
        "mestari/ready/vasara/tests.rs",
        // The error types a run stops with because of how it was started; whether it may run on
        // the host is decided in `mod.rs` and `sandbox`.
        "mestari/started.rs",
        // The run's summary on stderr, moved out of `mod.rs`: it prints lines and decides nothing.
        "mestari/summary.rs",
        // Reads the log only, as `live.rs` does, and starts no process.
        "mestari/record.rs",
        // The record's Markdown, moved out of `record.rs`; renders data only.
        "mestari/record/markdown.rs",
        // When an idle pass surveys, read from the log and `.paja/queue`; the survey's agent,
        // sandbox and checkout are `survey.rs`'s.
        "mestari/survey/due.rs",
        // What the survey's agent is given: read from git, no agent or permission in it.
        "mestari/survey/given.rs",
        // Jono's sync and Posti's notice, called in turn; the decisions are theirs.
        "mestari/sync.rs",
        // What an agent is told about its turn limit and the builder's hand-over feedback:
        // text from data, as `builder.rs`'s prompt is; the cap is `.paja/models`'.
        "mestari/turns.rs",
        "mestari/usage.rs",
        "posti.rs",
        // The notice of unknown roles, moved out of `posti.rs`.
        "posti/roles.rs",
        "run/verdict.rs",
        "settings.rs",
        "settings/models.rs",
        "usage.rs",
        // How close each role's steps came to their turn limit, read from the log, as `usage.rs`.
        "usage/limits.rs",
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let prefixes = super::lines(&std::fs::read_to_string(root.join(".leima/high-risk")).unwrap());
    let src = root.join("crates/paja/src");
    let mut seen = 0;
    for crate_src in ["crates/paja/src", "crates/leima/src"] {
        let top = root.join(crate_src);
        let mut dirs = vec![top.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                // Always `/`, as `.leima/high-risk` writes paths, on Windows too.
                let relative = path
                    .strip_prefix(&top)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                let full = format!("{crate_src}/{relative}");
                let standard = top == src && STANDARD.contains(&relative.as_str());
                assert!(
                    is_high_risk(&full, &prefixes) || standard,
                    "{full} is neither in .leima/high-risk nor in this test's standard-risk \
                     list; decide which it is"
                );
                seen += 1;
            }
        }
    }
    // The walk reached the subdirectories, where most of Mestari's code is.
    assert!(
        seen > 25,
        "only {seen} source files found under {}",
        src.display()
    );
    // Each listed file still exists, so the list can't hide a rename.
    for name in STANDARD {
        assert!(
            src.join(name).is_file(),
            "{name} is listed as standard risk but is gone"
        );
    }
}

#[test]
fn sandbox_and_platform_are_high_risk() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.leima/high-risk"),
    )
    .unwrap();
    let prefixes = super::lines(&text);
    for file in ["crates/paja/src/sandbox.rs", "crates/leima/src/platform.rs"] {
        assert!(is_high_risk(file, &prefixes), "{file}");
    }
}

#[test]
fn the_high_risk_mestari_files_are_listed_and_the_rest_are_not() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.leima/high-risk"),
    )
    .unwrap();
    let prefixes = super::lines(&text);
    for file in ["agent.rs", "land.rs", "mod.rs", "plan.rs"] {
        let path = format!("crates/paja/src/mestari/{file}");
        assert!(is_high_risk(&path, &prefixes), "{path}");
    }
    for file in ["usage.rs", "progress.rs", "follow_ups.rs", "builder.rs"] {
        let path = format!("crates/paja/src/mestari/{file}");
        assert!(!is_high_risk(&path, &prefixes), "{path}");
    }
}

#[test]
fn every_boundary_entry_exists_and_is_high_risk() {
    // Read from the working tree, so an edit is judged before it is committed.
    const HIGH_RISK_FILE: &str = ".leima/high-risk";
    const BOUNDARY_FILE: &str = ".leima/boundary";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
    let high_risk = leima::kaava::lines(&read(HIGH_RISK_FILE));
    let boundary = leima::kaava::lines(&read(BOUNDARY_FILE));
    assert!(!boundary.is_empty(), "{} lists nothing", BOUNDARY_FILE);
    for entry in &boundary {
        // A renamed or removed file would leave the boundary silently open.
        assert!(
            root.join(entry).exists(),
            "{entry} is in {} but doesn't exist; name it as it is now",
            BOUNDARY_FILE
        );
        assert!(
            is_high_risk(entry, &high_risk),
            "{entry} is in {} but not in {}; every boundary path is high risk",
            BOUNDARY_FILE,
            HIGH_RISK_FILE
        );
    }
}
