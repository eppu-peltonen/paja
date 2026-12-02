//! What a reviewer is asked, and the shape of its answer: the review prompt, with the blockers
//! and the finding kinds it judges by, and the schema its verdict is held to.

use serde_json::{json, Value};

use super::builder::answers;
use super::follow_ups::Finding;
use super::{programs_prose, ReviewVerdict, Reviewing};
use crate::jono::WorkItem;

/// The design rules a reviewer judges by when the project's CLAUDE.md has none of its own.
pub(super) const DESIGN_FLOOR: &str = "- One owner per decision.\n\
     - Code that decides doesn't start processes or touch files, network or clock.\n\
     - Outside data is parsed once, where it enters.\n\
     - A new case is not appended to a unit already too long.\n\
     - No check is switched off to pass.\n\
     - An abstraction with one implementation that hides nothing is not added.";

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
    let (checked, prior, noted) = (reviewing.checked, reviewing.prior, reviewing.noted);
    // A first review reads the whole change, and the interface around it; a later one judges
    // only the fix for the blockers an earlier review named, so review rounds converge instead
    // of starting over.
    let full = format!(
        "The change is the diff above (`git diff {base}...HEAD`). Read it cold against the \
         issue. Read the public surface of each module it touches, and the callers of anything \
         it makes public, not only the diff."
    );
    let scope = match prior {
        None if noted.is_empty() => full,
        None => format!(
            "{full} An earlier review of it noted these findings outside the change; repeat in \
             your `follow_ups` the ones that still apply:\n\n{}\n",
            noted
                .iter()
                .map(Finding::shown)
                .collect::<Vec<_>>()
                .join("\n\n")
        ),
        Some(prior) => format!(
            "An earlier review of this change (at {reviewed}) asked for these fixes:\n\n{blockers}\n\n\
             Judge only the fix, the diff above (`git diff {reviewed}..HEAD`). Check that each of \
             those is settled and that the fix adds no problem. That review read the whole change \
             and named every finding it had, so don't reopen the rest. It also noted these \
             findings outside the change; repeat in your `follow_ups` the ones that still apply:\n\n{follow_ups}\n",
            reviewed = prior.reviewed,
            blockers = prior.blockers,
            follow_ups = if prior.follow_ups.is_empty() {
                "(none)".to_string()
            } else {
                prior
                    .follow_ups
                    .iter()
                    .map(Finding::shown)
                    .collect::<Vec<_>>()
                    .join("\n\n")
            }
        ),
    };
    // What every reviewer of a round shares comes first (issue, answers, diff), and the
    // role-specific text last, so a second reviewer on the same model reuses the cached prefix.
    format!(
        "Issue #{number}: {title}\n\n{body}\n{answers}\n{diff}\n\n\
         You are an independent reviewer for this project. You did not write this change; decide \
         whether it lands.\n\n{scope} You already have the diff, so read only the surrounding \
         code you need. Judge it by the rules in CLAUDE.md as they are on the default branch: the CLAUDE.md in \
         your system prompt is the default branch's copy, not the branch's, so don't read it again.\n\n\
         Judge the change against its issue. Verdicts: `land` if it does what the issue asks and \
         has no blocker; `changes` only for blockers, naming every blocker in the whole diff in \
         `comments` (a later review reads only the fix); `escalate` with a question only when the issue's \
         intent is unclear or the change would weaken a check (a person must decide). A blocker \
         is a bug in what the issue asks for, a security hole the change opens, a broken \
         CLAUDE.md rule, missing tests for the new behaviour, or a design rule the change \
         breaks: one of the project's design rules in CLAUDE.md, or, when it has none, one of \
         the rules below. For a design blocker, `comments` names the rule, the place in the \
         code and the change that settles it; a design opinion that names no rule is a `nit` \
         or is left out. Too much structure breaks the rules as surely as too little: an \
         interface nothing else implements, a layer that only passes calls on, an option \
         nobody asked for. Judge only the code the change adds or edits: code already there \
         that breaks a rule is `outside`, unless the change makes it worse (adds a case to a \
         function already too long, adds a caller to a leak).\n\n{departure}\
         The design rules when CLAUDE.md has none:\n{floor}\n\n\
         Anything else goes in \
         `follow_ups`, one finding each, starting with a short title line, at most five, each \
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
         {checked}, the commit you are judging, so don't run them again. {probe}Read-only git \
         is fine; you can't change files.\n",
        floor = DESIGN_FLOOR,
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

/// The schema a reviewer's answer is held to: its verdict, and its findings each marked with a
/// kind [`Finding`] reads.
pub(super) fn review_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": ReviewVerdict::SCHEMA},
            "summary": {"type": "string"},
            "comments": {"type": "string"},
            "question": {"type": "string"},
            "follow_ups": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["bug", "risk", "design", "nit", "outside"]
                        },
                        "finding": {"type": "string"}
                    },
                    "required": ["kind", "finding"]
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
        }
    }

    fn first_review() -> String {
        review_prompt(&item(), "base1", &judging("abc123", None), "DIFF", &[], &[])
    }

    #[test]
    fn a_broken_design_rule_is_a_blocker_that_names_the_rule_the_place_and_the_fix() {
        let prompt = first_review();
        assert!(
            prompt.contains("or a design rule the change breaks: one of the project's design rules in CLAUDE.md, or, when it has none, one of the rules below"),
            "{prompt}"
        );
        assert!(
            prompt.contains(
                "`comments` names the rule, the place in the code and the change that settles it"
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
    fn the_floor_and_both_directions_of_structure_are_in_the_prompt() {
        let prompt = first_review();
        assert!(prompt.contains(DESIGN_FLOOR), "{prompt}");
        assert_eq!(DESIGN_FLOOR.lines().count(), 6);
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
    fn every_kind_in_the_schema_reads_as_a_finding() {
        let schema = review_schema();
        let kinds = &schema["properties"]["follow_ups"]["items"]["properties"]["kind"]["enum"];
        let kinds = kinds.as_array().unwrap();
        assert!(kinds.contains(&json!("design")), "{kinds:?}");
        for kind in kinds {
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
