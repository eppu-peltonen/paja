//! What a reviewer is asked, and the shape of its answer: the review prompt, with the blockers
//! and the finding kinds it judges by, and the schema its verdict is held to.

use serde_json::{json, Value};

use super::builder::answers;
use super::checks::Repeated;
use super::follow_ups::Finding;
use super::problems::{property, report_problems, Reports};
use super::{programs_prose, ReviewVerdict, Reviewing};
use crate::design::{AGENT_RULES, DESIGN_RULES};
use crate::jono::WorkItem;

/// How a reviewer holds a change to Paja Desk's screen to the Desk rules in CLAUDE.md (and the
/// design system `docs/design/desk.md` states), as it holds code to the design rules.
const DESK_BLOCKER: &str = "A change under `desk/ui/` that breaks one of the Desk rules in \
     CLAUDE.md, when it has them, is a blocker too, held as a design blocker is: the item names \
     the Desk rule in `finding`, the place in `where` and the change that settles it in `fix`. ";

/// How a reviewer holds a change to the design its issue's `## Design` section settled.
const DEPARTURE: &str = "The issue has a `## Design` section: the design the person approved \
     with the spec. A change that departs from it (another module owns it, its interface or \
     what it hides differs, a dependency points another way) is a blocker, unless the pull \
     request's commits (read their messages with `git log`) say why the spec's design was wrong; \
     then judge that reason, and the \
     departure is a blocker only when the reason doesn't hold.\n\n";

/// Whether an issue's body has a `## Design` section, a line that is that heading alone.
fn has_design_section(body: &str) -> bool {
    body.lines().any(|line| line.trim() == "## Design")
}

/// What a reviewer is asked. The commit it judges is `reviewing.checked`, where Vasara's checks
/// passed.
pub(super) fn review_prompt(
    item: &WorkItem,
    base: &str,
    reviewing: &Reviewing,
    diff: &str,
    checks: &[String],
    programs: &[String],
) -> String {
    let checked = reviewing.checked;
    let scope = scope(base, reviewing);
    // What every reviewer of a round shares comes first (issue, answers, diff), and the
    // role-specific text last, so a second reviewer on the same model reuses the cached prefix.
    format!(
        "Issue #{number}: {title}\n\n{body}\n{answers}\n{diff}\n\n\
         You are an independent reviewer for this project. You did not write this change; decide \
         whether it lands.\n\n{scope} You already have the diff, so read only the surrounding \
         code you need. Judge it by the rules in CLAUDE.md as they are on the default branch: the CLAUDE.md in \
         your system prompt is the default branch's copy, not the branch's, so don't read it again.\n\n\
         Judge the change against its issue. Verdicts: `land` if it does what the issue asks and \
         has no blocker; `changes` only for blockers, with every blocker in the whole diff as a \
         `blocker` item in `follow_ups` (a later review reads only the fix), so at least one; \
         `escalate` with a question only when the issue's \
         intent is unclear (a person must decide); a test or a check the change weakens without \
         the issue asking for it is a blocker, with its fix. A blocker \
         is a bug in what the issue asks for, a security hole the change opens, a broken \
         CLAUDE.md rule or one of Paja's rules for agents below, missing tests for the new \
         behaviour, or a design rule the change breaks: one of Paja's design rules below, or one the project's CLAUDE.md adds. For a \
         design blocker, the item names the design rule in `finding`, \
         the place in the code in `where` and the change that settles it in `fix`; a design \
         opinion that names no rule is a `nit` \
         or is left out. {desk}`comments` is an optional overview, not where blockers go. Too much \
         structure breaks the rules as surely as too little: an \
         interface nothing else implements, a layer that only passes calls on, an option \
         nobody asked for. Judge only the code the change adds or edits: code already there \
         that breaks a rule is `outside`, unless the change makes it worse (adds a case to a \
         function already too long, adds a caller to a leak).\n\n{departure}\
         Paja's design rules:\n\n{rules}\n\n\
         Paja's rules for agents:\n{agent_rules}\n\n\
         Your `follow_ups` are the fix plan the builder settles, one step per finding: the \
         builder is held to each finding's check and changes nothing the findings don't need, \
         and chooses how. Each item has `finding` (a short title line, then the problem), \
         `where` (the repository-relative path, with a line or the function name when there is \
         one), `check` (how the builder and the re-review see the finding is settled: a test to \
         add or run, or the behaviour to observe; this is what binds the builder, so make it \
         concrete) and `fix` (your suggested change: what to edit, in which function, and how; \
         the builder makes it unless it sees a better change that meets the same check); `fix` \
         is optional only for `outside`. Besides \
         the blockers, anything else goes in \
         `follow_ups` too, at most five, each \
         marked with its `kind`: `bug` for a wrong result in the change, `risk` for a security \
         or data-loss risk or a missing test for behaviour that could break, `design` for a \
         real design improvement in the change that breaks no rule, `nit` for style, \
         naming, comment wording or a small refactor, `outside` for a real bug in code the \
         change doesn't touch. Paja sends every finding except `outside` back to the builder, \
         who fixes it in this change (so a `land` verdict with such findings runs another \
         round), and no issue is filed for any. Leave out ideas that are none of these, and a \
         nit that isn't worth a round. `outside` findings and any still open at the round \
         limit are listed in the public pull request, so never copy secrets, environment \
         details or run output into them.\n\n\
         Vasara's checks (every command in `.paja/checks` on the default branch: {checks}) already passed at \
         {checked}, the commit you are judging, so don't run them again. {repeated}{probe}\
         Read-only git is fine; you can't change files.\n\n{report}\n",
        report = report_problems(Reports::Schema("problems")),
        repeated = reviewing.repeated.map(repeated_check).unwrap_or_default(),
        rules = DESIGN_RULES,
        agent_rules = AGENT_RULES,
        desk = DESK_BLOCKER,
        departure = if has_design_section(&item.body) {
            DEPARTURE
        } else {
            ""
        },
        probe = if programs.is_empty() {
            "Bash is limited to local git, so read the code to judge a behaviour. ".to_string()
        } else {
            format!(
                "To probe a behaviour, run one named test or the project itself, with Bash \
                 limited to {} and long output piped through `tail -n 80` or `grep`. ",
                programs_prose(programs)
            )
        },
        checks = checks
            .iter()
            .map(|c| format!("`{c}`"))
            .collect::<Vec<_>>()
            .join(", "),
        number = item.number,
        title = item.title,
        body = item.body,
        answers = answers(item)
    )
}

/// What a reviewer is told of a check that failed on the commit and passed when run again: a
/// blocker when the change could be why it failed.
fn repeated_check(repeated: &Repeated) -> String {
    format!(
        "But `{command}` failed the first time it ran on this commit and passed when run again \
         on it, so a test may fail only sometimes. The end of its first run's output:\n\n\
         {first}\n\n\
         Find what failed. If the change adds or touches it, or could have caused the failure \
         (timing, ordering, shared state or files, the environment), that is a blocker: name \
         what failed in `finding` and how to make it pass every time in `fix`. If the change \
         has nothing to do with it, judge the change as you would otherwise. ",
        command = repeated.command,
        first = repeated.first,
    )
}

/// What the review reads: a first review the whole change, and the interface around it; a later
/// one only the fix for the plan an earlier review handed the builder, judged by each step's
/// check, with where the builder said it settled a step another way, so review rounds converge
/// instead of starting over.
fn scope(base: &str, reviewing: &Reviewing) -> String {
    let full = format!(
        "The change is the diff above (`git diff {base}...HEAD`). Read it cold against the \
         issue. Read the public surface of each module it touches, and the callers of anything \
         it makes public, not only the diff."
    );
    let shown = |findings: &[Finding]| {
        findings
            .iter()
            .map(Finding::shown)
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let Some(prior) = reviewing.prior else {
        if reviewing.noted.is_empty() {
            return full;
        }
        return format!(
            "{full} An earlier review of it noted these findings outside the change; repeat in \
             your `follow_ups` the ones that still apply:\n\n{}\n",
            shown(reviewing.noted)
        );
    };
    let settled = if reviewing.settled.is_empty() {
        "No `Settled:` lines were passed on.".to_string()
    } else {
        format!(
            "The builder's final message said it settled these steps another way than \
             suggested, each with what it did and why:\n\n{}",
            reviewing.settled.join("\n")
        )
    };
    format!(
        "An earlier review of this change (at {reviewed}) handed the builder this fix \
         plan:\n\n{blockers}\n\n{settled}\n\n\
         Judge only the fix, the diff above (`git diff {reviewed}..HEAD`). For each step, \
         decide whether its check holds, not whether its suggested fix was made: a step \
         settled another way than suggested is settled when its check holds, and is not a new \
         finding by that fact alone. Check too that the fix changes nothing the findings don't \
         need and adds no problem. That review read the whole change \
         and named every finding it had, so don't reopen the rest. It also noted these \
         findings outside the change; repeat in your `follow_ups` the ones that still apply:\n\n{follow_ups}\n",
        reviewed = prior.reviewed,
        blockers = prior.blockers,
        follow_ups = if prior.follow_ups.is_empty() {
            "(none)".to_string()
        } else {
            shown(&prior.follow_ups)
        }
    )
}

/// The kinds of finding in the change, each a step of the fix plan with its `fix` and `check`.
const IN_THE_CHANGE: [&str; 5] = ["blocker", "bug", "risk", "design", "nit"];

/// The schema a reviewer's answer is held to: its verdict, and its findings each marked with a
/// kind [`Finding`] reads, and written as a step of the fix plan: every one names where, and
/// one in the change also the fix and its check.
pub(super) fn review_schema() -> Value {
    let item = |kinds: &[&str], required: &[&str]| {
        json!({
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": kinds},
                "finding": {"type": "string"},
                "where": {"type": "string"},
                "fix": {"type": "string"},
                "check": {"type": "string"}
            },
            "required": required
        })
    };
    json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": ReviewVerdict::SCHEMA},
            "summary": {"type": "string"},
            "comments": {"type": "string"},
            "question": {"type": "string"},
            "problems": property(),
            "follow_ups": {
                "type": "array",
                "items": {
                    "anyOf": [
                        item(&IN_THE_CHANGE, &["kind", "finding", "where", "fix", "check"]),
                        item(&["outside"], &["kind", "finding", "where", "check"])
                    ]
                }
            }
        },
        "required": ["verdict", "summary"]
    })
}

#[cfg(test)]
mod tests {
    use super::super::{FindingKind, Prior};
    use super::*;

    fn item() -> WorkItem {
        WorkItem {
            repo: "acme/app".into(),
            number: 9,
            title: "T".into(),
            body: "B".into(),
            url: String::new(),
            open: true,
            status: crate::jono::Status::Active,
            note: None,
            usage: None,
            answers: Vec::new(),
            waiting_on: Vec::new(),
            waiting_on_person: Vec::new(),
            priority: Default::default(),
            claim: None,
            brief: None,
            talk: Vec::new(),
        }
    }

    /// A review of `checked`, after `prior` when there is one, with nothing noted outside it.
    fn judging<'a>(checked: &'a str, prior: Option<&'a Prior>) -> Reviewing<'a> {
        Reviewing {
            checked,
            prior,
            noted: &[],
            settled: &[],
            repeated: None,
        }
    }

    fn first_review() -> String {
        review_prompt(&item(), "base1", &judging("abc123", None), "DIFF", &[], &[])
    }

    #[test]
    fn the_reviewers_prompt_says_how_to_report_a_problem() {
        let prompt = first_review();
        assert!(
            prompt.contains(&report_problems(Reports::Schema("problems"))),
            "{prompt}"
        );
        assert!(review_schema()["properties"]["problems"].is_object());
    }

    #[test]
    fn a_broken_design_rule_is_a_blocker_that_names_the_rule_the_place_and_the_fix() {
        let prompt = first_review();
        assert!(
            prompt.contains(
                "or a design rule the change breaks: one of Paja's design rules below, or one the \
                 project's CLAUDE.md adds."
            ),
            "{prompt}"
        );
        assert!(
            prompt.contains(
                "the item names the design rule in `finding`, the place in the code in `where` \
                 and the change that settles it in `fix`"
            ),
            "{prompt}"
        );
        assert!(
            prompt.contains("a design opinion that names no rule is a `nit` or is left out"),
            "{prompt}"
        );
        assert!(prompt.contains("`design` for a real design improvement"));
        assert!(prompt.contains("code already there that breaks a rule is `outside`"));
    }

    #[test]
    fn a_change_to_desk_that_breaks_a_desk_rule_is_a_blocker_that_names_the_rule_the_place_and_the_fix(
    ) {
        let prompt = first_review();
        assert!(
            prompt.contains(
                "A change under `desk/ui/` that breaks one of the Desk rules in CLAUDE.md, when it \
                 has them, is a blocker too"
            ),
            "{prompt}"
        );
        assert!(
            prompt.contains(
                "the item names the Desk rule in `finding`, the place in `where` and the change \
                 that settles it in `fix`"
            ),
            "{prompt}"
        );
    }

    #[test]
    fn pajas_design_rules_and_both_directions_of_structure_are_in_the_prompt() {
        let prompt = first_review();
        assert!(
            prompt.contains(&format!(
                "Paja's design rules:\n\n{DESIGN_RULES}\n\nPaja's rules for agents:\n{AGENT_RULES}"
            )),
            "{prompt}"
        );
        assert!(
            prompt.contains("a broken CLAUDE.md rule or one of Paja's rules for agents below"),
            "{prompt}"
        );
        assert!(prompt.contains(
            "Too much structure breaks the rules as surely as too little: an interface nothing \
             else implements, a layer that only passes calls on, an option nobody asked for."
        ));
    }

    #[test]
    fn a_departure_from_the_issues_design_is_judged_only_when_it_has_one() {
        let rule = "A change that departs from it";
        assert!(!first_review().contains(rule));
        let mut spec = item();
        spec.body = "## Goal\n\nG.\n\n## Design-ish notes\n\nN.\n".into();
        let prompt = review_prompt(&spec, "b", &judging("c", None), "D", &[], &[]);
        assert!(!prompt.contains(rule), "{prompt}");
        spec.body = "## Goal\n\nG.\n\n## Design\n\nThe board owns it.\n".into();
        let prompt = review_prompt(&spec, "b", &judging("c", None), "D", &[], &[]);
        assert!(prompt.contains(DEPARTURE), "{prompt}");
        assert!(prompt.contains("is a blocker, unless the pull request's commits"));
        assert!(prompt.contains("say why the spec's design was wrong; then judge that reason"));
    }

    #[test]
    fn a_first_review_reads_the_interface_and_a_re_review_only_the_fix() {
        let interface = "Read the public surface of each module it touches, and the callers of \
                         anything it makes public";
        assert!(first_review().contains(interface));
        let prior = Prior {
            reviewed: "old456".into(),
            blockers: "Fix the parser.".into(),
            follow_ups: Vec::new(),
        };
        let again = review_prompt(&item(), "b", &judging("c", Some(&prior)), "D", &[], &[]);
        assert!(!again.contains(interface), "{again}");
        assert!(again.contains("Judge only the fix"), "{again}");
    }

    #[test]
    fn the_shared_prefix_is_the_issue_the_answers_and_the_diff() {
        let item = item();
        let prefix = format!("Issue #9: T\n\nB\n{}\nDIFF\n\n", answers(&item));
        let prior = Prior {
            reviewed: "old456".into(),
            blockers: "Fix it.".into(),
            follow_ups: Vec::new(),
        };
        for prompt in [
            first_review(),
            review_prompt(&item, "b", &judging("c", Some(&prior)), "DIFF", &[], &[]),
        ] {
            let role = prompt.find("You are an independent reviewer").unwrap();
            assert_eq!(&prompt[..role], prefix);
        }
    }

    #[test]
    fn every_finding_is_a_plan_step_and_only_outside_may_leave_out_the_fix() {
        let schema = review_schema();
        let shapes = schema["properties"]["follow_ups"]["items"]["anyOf"]
            .as_array()
            .unwrap();
        assert_eq!(shapes.len(), 2);
        assert_eq!(
            shapes[0]["required"],
            json!(["kind", "finding", "where", "fix", "check"])
        );
        assert_eq!(
            shapes[0]["properties"]["kind"]["enum"],
            json!(["blocker", "bug", "risk", "design", "nit"])
        );
        assert_eq!(shapes[1]["properties"]["kind"]["enum"], json!(["outside"]));
        assert_eq!(
            shapes[1]["required"],
            json!(["kind", "finding", "where", "check"])
        );
        let prompt = first_review();
        for point in [
            "Your `follow_ups` are the fix plan the builder settles, one step per finding",
            "the builder is held to each finding's check",
            "this is what binds the builder",
            "`fix` (your suggested change",
            "unless it sees a better change that meets the same check",
            "with every blocker in the whole diff as a `blocker` item in `follow_ups`",
            "`comments` is an optional overview, not where blockers go.",
            "listed in the public pull request, so never copy secrets",
        ] {
            assert!(prompt.contains(point), "{point}\n\n{prompt}");
        }
        // The fix is a suggestion: nothing says it must leave the builder no choice.
        for gone in [
            "doesn't choose between approaches",
            "pick one and say why",
            "the exact change",
            "makes the change each step names and no other",
        ] {
            assert!(!prompt.contains(gone), "{gone}\n\n{prompt}");
        }
    }

    #[test]
    fn a_check_that_passed_only_when_repeated_is_a_blocker_when_the_change_could_cause_it() {
        assert!(!first_review().contains("passed when run again"));
        let repeated = Repeated {
            command: "cargo test".into(),
            first: "timing::waits ... FAILED".into(),
        };
        let reviewing = Reviewing {
            repeated: Some(&repeated),
            ..judging("abc123", None)
        };
        let prompt = review_prompt(&item(), "base1", &reviewing, "DIFF", &[], &[]);
        assert!(
            prompt.contains("`cargo test` failed the first time it ran on this commit"),
            "{prompt}"
        );
        assert!(prompt.contains("timing::waits ... FAILED"), "{prompt}");
        assert!(
            prompt.contains("If the change adds or touches it, or could have caused the failure"),
            "{prompt}"
        );
    }

    #[test]
    fn a_re_review_judges_each_step_by_its_check_and_reads_each_settled_line() {
        let prior = Prior {
            reviewed: "old456".into(),
            blockers: "1. [blocker] a.rs:3: Wrong sum. Check: Test z. Suggested fix: Add y.".into(),
            follow_ups: Vec::new(),
        };
        let settled = ["Settled: 1 — y lives in b.rs now, so the sum adds it there".to_string()];
        let reviewing = Reviewing {
            checked: "c",
            prior: Some(&prior),
            noted: &[],
            settled: &settled,
            repeated: None,
        };
        let prompt = review_prompt(&item(), "b", &reviewing, "D", &[], &[]);
        assert!(prompt.contains(&prior.blockers), "{prompt}");
        assert!(prompt.contains("Check: Test z"), "{prompt}");
        assert!(prompt.contains(&settled[0]), "{prompt}");
        for point in [
            "decide whether its check holds, not whether its suggested fix was made",
            "is not a new finding by that fact alone",
            "changes nothing the findings don't need",
        ] {
            assert!(prompt.contains(point), "{point}\n\n{prompt}");
        }
        assert!(!prompt.contains("done as written"), "{prompt}");
        let none = review_prompt(&item(), "b", &judging("c", Some(&prior)), "D", &[], &[]);
        assert!(
            none.contains("No `Settled:` lines were passed on."),
            "{none}"
        );
    }

    #[test]
    fn two_reviewers_findings_are_one_numbered_plan_for_the_fix_and_the_re_review() {
        use super::super::decide::{decide, Happened, Reviewed, RunState};
        use super::super::{Review, ReviewVerdict};
        let answer = |findings: Value| -> Review {
            serde_json::from_value(json!({"verdict": "changes", "summary": "s",
                "follow_ups": findings}))
            .unwrap()
        };
        let first = answer(json!([
            {"kind": "blocker", "finding": "Drops the last line", "where": "src/parse.rs:12",
             "fix": "Keep the remainder in `split`.", "check": "A test parses `a\\nb`."},
            {"kind": "outside", "finding": "Old bug", "where": "src/old.rs", "check": "None."}
        ]));
        let second = answer(json!([
            {"kind": "blocker", "finding": "No test for the end", "where": "src/parse.rs:12",
             "fix": "Add `parses_the_last_line`.", "check": "`cargo test parses` passes."}
        ]));
        assert_eq!(second.verdict, ReviewVerdict::Changes);
        let mut state = RunState::new("base1", "main");
        state.checked = "head1".into();
        state.risky = true;
        let (_, state) = decide(
            state,
            1,
            Happened::Review(Reviewed::Verdicts(vec![first, second])),
        );
        let plan = "1. (reviewer 1) [blocker] src/parse.rs:12: Drops the last line. Check: A \
             test parses `a\\nb`. Suggested fix: Keep the remainder in `split`.\n\n\
             2. (reviewer 2) [blocker] src/parse.rs:12: No test for the end. Check: `cargo test \
             parses` passes. Suggested fix: Add `parses_the_last_line`.\n\n\
             Steps 1 and 2 name the same place (src/parse.rs:12): make the one change that \
             meets both checks, and say what it was with a `Settled:` line.";
        // The fix round's feedback is the plan, each step with its check and its fix marked as
        // a suggestion, with how to settle it.
        assert!(state.feedback.contains(plan), "{}", state.feedback);
        assert!(state.feedback.contains(
            "Settle every finding below so that its check holds. Each suggested fix is the \
             reviewer's proposal: use it unless you see a better change that meets the same \
             check. Change nothing the findings don't need. For each finding you settle another \
             way than suggested, end your final message with a line \
             `Settled: <step> — <what was done and why>`."
        ));
        assert!(
            !state.feedback.contains("step by step"),
            "{}",
            state.feedback
        );
        assert!(!state.feedback.contains("Old bug"), "{}", state.feedback);
        // The re-review is handed the same plan.
        let prior = state.prior.expect("a prior");
        assert_eq!(prior.blockers, plan);
        let prompt = review_prompt(&item(), "b", &judging("c", Some(&prior)), "D", &[], &[]);
        assert!(prompt.contains(plan), "{prompt}");
    }

    #[test]
    fn every_kind_in_the_schema_reads_as_a_finding() {
        let schema = review_schema();
        let shapes = schema["properties"]["follow_ups"]["items"]["anyOf"]
            .as_array()
            .unwrap();
        let kinds: Vec<Value> = shapes
            .iter()
            .flat_map(|s| s["properties"]["kind"]["enum"].as_array().unwrap().clone())
            .collect();
        assert!(kinds.contains(&json!("design")), "{kinds:?}");
        for kind in &kinds {
            let finding: Finding =
                serde_json::from_value(json!({"kind": kind, "finding": "x"})).unwrap();
            assert_eq!(json!(finding.kind), *kind);
        }
        let design: Finding =
            serde_json::from_value(json!({"kind": "design", "finding": "Split run"})).unwrap();
        assert_eq!(design.kind, FindingKind::Design);
        assert_eq!(design.shown(), "[design] Split run");
    }
}
