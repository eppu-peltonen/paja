//! Owns what the builder is told: its prompt, how it asks the person a question, and the
//! person's answers it is given; and what a build step gave, read from its final message.
//!
//! Used by: `mod`, `arbiter`, `review`.

use super::problems::{problems_in, report_problems, Reports, PROBLEM};
use super::session::Answer;
use super::turns::near_the_limit;
use super::{programs_prose, QUICK_FILE};
use crate::design::{AGENT_RULES, DESIGN_RULES};
use crate::jono::{self, WorkItem};
use crate::run::StepUsage;

/// How the builder asks the person for a decision: a line of its final message starting with
/// this, followed by the question.
pub(super) const ASK: &str = "PAJA-QUESTION:";

/// How the builder says the checks can't run because the environment installs the wrong
/// toolchain: a line of its final message starting with this, followed by what the checks need.
const NEED: &str = "PAJA-ENVIRONMENT:";

/// What the builder is told about an environment that installs the wrong toolchain.
pub(super) const BUILDER_TELLS: &str = "When the checks can't run because the project's \
     environment installs the wrong toolchain (`.paja/setup` or the CI workflow installs another \
     version than the project needs, such as an older SDK than `global.json` pins), don't work \
     around it, don't edit those files and don't ask the person: commit what works, and end \
     your final message with a line that starts with `PAJA-ENVIRONMENT:` followed by the \
     toolchain and version the checks need and where the project pins it. Paja then changes \
     the setup script and the CI toolchain version itself, on the default branch, and the run \
     goes on once that change is there.";

/// What the builder's final message `text` says the checks need from the environment, when it
/// has a [`NEED`] line.
fn need_in(text: &str) -> Option<String> {
    let start = text
        .match_indices(NEED)
        .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))?
        .0;
    let rest = &text[start + NEED.len()..];
    let need = rest.lines().next().unwrap_or_default().trim();
    (!need.is_empty()).then(|| need.to_string())
}

/// What the builder is asked. `programs` are the ones `.paja/commands` lets it run; `structure`
/// is whether the default branch has structure rules (`.paja/structure`).
pub(super) fn builder_prompt(
    item: &WorkItem,
    programs: &[String],
    checks: &[String],
    structure: bool,
) -> String {
    format!(
        "You are Paja's builder. Implement this GitHub issue in the current checkout, following \
         CLAUDE.md.\n\n{design}\n\nPaja's rules for agents, which the reviewers hold the change to \
         too:\n{AGENT_RULES}\n\n{checks} \
         Commit your work on the current branch (never push, never switch branches). Commit \
         with `git add -A && git commit -m '<message>'`, the message one single-quoted argument \
         that ends with `Closes #{number}`. Read and change files with the file tools; Bash is \
         only for {programs}, and Paja's deny-list hook blocks anything else (no `$(`, \
         heredocs or redirects). When output is long, pipe it through `tail -n 80` or `grep`. If the \
         issue leaves a decision only the person can make (what to build or what is out of scope, \
         not how to build it), don't put the question in code, tests or commits: commit nothing, \
         and end your final message with a line that starts with `{ASK}` followed by the \
         question, the options and your recommendation. Paja then asks the person on the \
         issue. {environment} {near} {report}\n\nIssue #{number}: {title}\n\n{body}\n{answers}",
        environment = BUILDER_TELLS,
        checks = which_checks(checks),
        report = report_problems(Reports::Line),
        design = design_step(structure),
        near = near_the_limit(),
        number = item.number,
        programs = programs_prose(programs),
        title = item.title,
        body = item.body,
        answers = answers(item)
    )
}

/// Which checks the builder runs and which it leaves to Vasara, who runs every one of `checks`
/// (the commands in `.paja/checks`) on its commit after it finishes.
fn which_checks(checks: &[String]) -> String {
    let checks = checks
        .iter()
        .map(|c| format!("`{c}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Vasara runs every check in `.paja/checks` on the default branch ({checks}) on your \
         commit after you finish, and nothing is reviewed or landed unless they all pass there. \
         Where the default branch lists quick checks in `{QUICK_FILE}`, Paja also runs them when \
         you finish, and a failure sends you back to fix it. \
         Before you commit, run the quick ones (format, lint, build) and the tests that cover \
         what you changed, not the whole suite; run the whole suite only when you can't tell \
         which tests cover the change, and then once. When a check fails for a reason that has \
         nothing to do with your change, don't run the suite in a loop or under load to \
         reproduce it: fix it when the cause is clear from the output, and otherwise say so on a \
         line that starts with `{PROBLEM}`. Your final message says which tests you ran."
    )
}

/// What a fix round's builder is told when it starts a fresh session: the round, on the
/// branch based on `base`, and the `feedback` to address first.
pub(super) fn another_round(base: &str, feedback: &str) -> String {
    format!(
        "This is another round on the same branch (based on {base}). Address this first:\n\n\
         {feedback}\n"
    )
}

/// What a fix round's builder is told when it resumes its own session: [`another_round`], and
/// which checks it runs, since that session may have started under another instruction.
pub(super) fn resumed_round(base: &str, feedback: &str, checks: &[String]) -> String {
    format!(
        "{}\n{}\n",
        another_round(base, feedback),
        which_checks(checks)
    )
}

/// The builder's design step: where the change belongs, and making room for it first.
fn design_step(structure: bool) -> String {
    let rules = if structure {
        "Vasara also checks the project's structure rules (`.paja/structure` on the default \
         branch), and switching a lint off is never the fix."
    } else {
        "Switching a lint off is never the fix."
    };
    format!(
        "Before writing, find the module that owns what the issue changes. Put the change there, \
         behind that module's interface, and keep private what callers don't need. Keep code \
         that decides apart from code that starts processes or touches files, network or the \
         clock. If the change doesn't fit (the function is already long, the data it needs is \
         read raw somewhere else, the seam it needs isn't there), make room first: one or more \
         commits that reshape the code with behaviour unchanged and the checks passing, then the \
         change. Don't append a case to a unit that is already too big. Don't add structure the \
         change doesn't need: no interface with one implementation that hides nothing, no \
         option nobody asked for. {rules} If making room is bigger than the change itself, \
         commit nothing and ask with `{ASK}`, recommending a preparatory issue this one should \
         depend on: that is a question of scope, which is the person's.\n\n\
         Paja's design rules, which the reviewers hold the change to (design rules in CLAUDE.md \
         add to them):\n\n{DESIGN_RULES}"
    )
}

/// The line that ends a fix round's feedback about the change's shape.
const FIX_THE_SHAPE: &str = "Fix the shape, not the symptom: split by responsibility, \
     don't trim lines or move code to hide it.";

/// Ends `feedback` with [`FIX_THE_SHAPE`] when what it sends back is about the change's shape:
/// a failed structure check, or a design blocker.
pub(super) fn end_with_shape(feedback: &mut String, about_shape: bool) {
    if about_shape {
        feedback.push_str(&format!("\n\n{FIX_THE_SHAPE}"));
    }
}

/// Whether a review's blockers hold a design blocker. A reviewer names the design rule a
/// change breaks in free text, so this reads the phrase the review prompt asks for.
pub(super) fn names_a_design_rule(blockers: &str) -> bool {
    blockers.to_lowercase().contains("design rule")
}

/// What one build step gave.
pub(super) struct Built {
    /// Its usage this round.
    pub(super) step: StepUsage,
    /// Its session's running totals, for a later resume.
    pub(super) totals: StepUsage,
    /// What it said the checks need from the environment ([`need_in`]).
    pub(super) environment: Option<String>,
    /// The question it asked instead of building, if any.
    pub(super) question: Option<String>,
    /// Its own account ([`account_of`]).
    pub(super) account: Option<String>,
    /// The steps of the fix plan it said it settled another way than suggested
    /// ([`settled_lines`]).
    pub(super) settled: Vec<String>,
    /// The problems with its environment it reported ([`problems_in`]).
    pub(super) problems: Vec<String>,
}

impl Built {
    /// The build that spent `step`, at `totals`, and gave `answer`.
    pub(super) fn of(step: StepUsage, totals: StepUsage, answer: &Answer) -> Self {
        Built {
            step,
            totals,
            environment: need_in(&answer.text),
            question: question_in(&answer.text),
            account: account_of(&answer.text),
            settled: settled_lines(&answer.text),
            problems: problems_in(&answer.text),
        }
    }
}

/// The question the builder asked in its final message `text`, if it asked one.
/// Its sibling for `PAJA-PROBLEM:` lines is [`problems::problems_in`](super::problems::problems_in),
/// kept with the problems module, which owns that format.
fn question_in(text: &str) -> Option<String> {
    let start = text
        .match_indices(ASK)
        .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))?
        .0;
    let question = text[start + ASK.len()..].trim();
    (!question.is_empty()).then(|| question.to_string())
}

/// The lines of the builder's final message `text` that say it settled a step of the fix plan
/// another way than suggested: each starts with `Settled:` (`Settled: <step> — <what was done
/// and why>`), as the fix plan asks, or with `Deviated:`, as builders before that wrote it.
fn settled_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Settled:") || line.starts_with("Deviated:"))
        .map(str::to_string)
        .collect()
}

/// The builder's own account of its session: its final message `text`, and the question it
/// asked when it asked one, each under a heading. None when the session said nothing.
fn account_of(text: &str) -> Option<String> {
    let question = question_in(text);
    // The result before the question's line, so the question isn't shown twice.
    let result = match &question {
        Some(_) => text
            .match_indices(ASK)
            .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))
            .map_or(text, |(at, _)| &text[..at]),
        None => text,
    }
    .trim();
    let mut account = String::new();
    if !result.is_empty() {
        account.push_str(&format!("## Result\n\n{result}"));
    }
    if let Some(question) = question {
        if !account.is_empty() {
            account.push_str("\n\n");
        }
        account.push_str(&format!("## Question\n\n{question}"));
    }
    (!account.is_empty()).then_some(account)
}

/// What a person answered to Paja's earlier questions on the item, for the agents' prompts.
/// Agents can't read the issue's comments, so this is how an answer reaches the next run.
pub(super) fn answers(item: &WorkItem) -> String {
    if item.answers.is_empty() {
        return String::new();
    }
    let mut text = String::from(
        "\nA person (or, where marked, Paja's arbiter agent) answered Paja's earlier questions \
         about this issue. The answers settle what the issue leaves open; follow them, and a \
         later answer over an earlier one:\n",
    );
    for answer in &item.answers {
        text.push('\n');
        text.push_str(&show_answer(answer));
    }
    text
}

/// One answer with the question it settles, as the prompts show it.
pub(super) fn show_answer(answer: &jono::Answer) -> String {
    let mut text = String::new();
    if let Some(question) = &answer.question {
        text.push_str(&format!("Question: {question}\n"));
    }
    let by = if answer.by_arbiter() {
        " (by the arbiter)"
    } else {
        ""
    };
    text.push_str(&format!("Answer{by}: {}\n", answer.answer));
    text
}

#[cfg(test)]
use serde_json::Value;

/// [`question_in`] the final message of a result shaped as an agent session's (`result`).
#[cfg(test)]
fn builder_question(out: &Value) -> Option<String> {
    question_in(out["result"].as_str()?)
}

/// [`account_of`] the final message of a result shaped as an agent session's (`result`).
#[cfg(test)]
fn builder_account(out: &Value) -> Option<String> {
    account_of(out["result"].as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_need_is_the_rest_of_its_own_line() {
        let text = "Committed the solver.\nPAJA-ENVIRONMENT: the .NET 11 SDK, pinned in \
                    global.json\nLeft: nothing";
        assert_eq!(
            need_in(text).as_deref(),
            Some("the .NET 11 SDK, pinned in global.json")
        );
        assert_eq!(need_in("No PAJA-ENVIRONMENT: here"), None);
        assert_eq!(need_in("PAJA-ENVIRONMENT:   \nmore"), None);
    }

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

    fn prompt(structure: bool) -> String {
        builder_prompt(&item(), &[], &["make test".to_string()], structure)
    }

    #[test]
    fn the_builder_decides_where_the_change_belongs_before_writing_it() {
        let prompt = prompt(true);
        let design = prompt.find("Before writing").unwrap();
        assert!(
            prompt.find("following CLAUDE.md").unwrap() < design,
            "{prompt}"
        );
        assert!(design < prompt.find("Issue #9").unwrap(), "{prompt}");
        for point in [
            // The owner, behind its interface.
            "find the module that owns what the issue changes. Put the change there, behind \
             that module's interface, and keep private what callers don't need.",
            // Deciding apart from mechanisms.
            "Keep code that decides apart from code that starts processes or touches files, \
             network or the clock.",
            // Make room first.
            "If the change doesn't fit (the function is already long, the data it needs is read \
             raw somewhere else, the seam it needs isn't there), make room first: one or more \
             commits that reshape the code with behaviour unchanged and the checks passing, then \
             the change. Don't append a case to a unit that is already too big.",
            // No structure the change doesn't need.
            "no interface with one implementation that hides nothing, no option nobody asked for",
            // The structure rules, and no lint switched off.
            "Vasara also checks the project's structure rules (`.paja/structure` on the default \
             branch), and switching a lint off is never the fix.",
            // Room bigger than the change is a question of scope.
            "If making room is bigger than the change itself, commit nothing and ask with \
             `PAJA-QUESTION:`, recommending a preparatory issue this one should depend on: that \
             is a question of scope, which is the person's.",
        ] {
            assert!(prompt.contains(point), "{point}\n\n{prompt}");
        }
        assert!(
            prompt.contains(&format!(
                "Paja's design rules, which the reviewers hold the change to (design rules in \
                 CLAUDE.md add to them):\n\n{DESIGN_RULES}\n\nPaja's rules for agents"
            )),
            "{prompt}"
        );
    }

    #[test]
    fn the_builder_is_given_paja_s_rules_for_agents() {
        let prompt = prompt(true);
        assert!(
            prompt.contains(&format!(
                "Paja's rules for agents, which the reviewers hold the change to too:\n\
                 {AGENT_RULES}\n\nVasara runs every check"
            )),
            "{prompt}"
        );
    }

    /// What every prompt that sets the builder to work says about the checks.
    fn says_who_runs_which_checks(prompt: &str) {
        for point in [
            // Every check, named, and Vasara runs them after the builder.
            "Vasara runs every check in `.paja/checks` on the default branch (`cargo fmt`, \
             `cargo test`) on your commit after you finish",
            // The quick ones and the related tests, not the whole suite.
            "run the quick ones (format, lint, build) and the tests that cover what you changed, \
             not the whole suite; run the whole suite only when you can't tell which tests cover \
             the change, and then once.",
            // An unrelated failure isn't reproduced in a loop.
            "When a check fails for a reason that has nothing to do with your change, don't run \
             the suite in a loop or under load to reproduce it: fix it when the cause is clear \
             from the output, and otherwise say so on a line that starts with `PAJA-PROBLEM:`.",
            // The quick checks run when it stops; the tests are still its to run.
            "Where the default branch lists quick checks in `.paja/quick`, Paja also runs them when \
             you finish, and a failure sends you back to fix it.",
            // The run record stays honest.
            "Your final message says which tests you ran.",
        ] {
            assert!(prompt.contains(point), "{point}\n\n{prompt}");
        }
    }

    #[test]
    fn the_builder_runs_the_tests_its_change_needs_and_leaves_the_suite_to_vasara() {
        let checks = ["cargo fmt".to_string(), "cargo test".to_string()];
        says_who_runs_which_checks(&builder_prompt(&item(), &[], &checks, true));
        let resumed = resumed_round("abc123", "The checks failed.", &checks);
        assert!(
            resumed.starts_with(&another_round("abc123", "The checks failed.")),
            "{resumed}"
        );
        says_who_runs_which_checks(&resumed);
    }

    #[test]
    fn a_fresh_fix_round_names_its_base_and_its_feedback() {
        assert_eq!(
            another_round("abc123", "Fix the parser."),
            "This is another round on the same branch (based on abc123). Address this \
             first:\n\nFix the parser.\n"
        );
    }

    #[test]
    fn the_builder_is_told_how_to_end_near_its_turn_limit() {
        let prompt = prompt(true);
        let near = prompt
            .find(&near_the_limit())
            .expect("told how to end near the limit");
        assert!(near < prompt.find("Issue #9").unwrap(), "{prompt}");
    }

    #[test]
    fn a_project_without_structure_rules_is_not_told_about_them() {
        let prompt = prompt(false);
        assert!(!prompt.contains(".paja/structure"), "{prompt}");
        assert!(!prompt.contains("structure rules"), "{prompt}");
        assert!(prompt.contains("Switching a lint off is never the fix."));
        assert!(prompt.contains("make room first"), "{prompt}");
    }

    #[test]
    fn a_step_settled_another_way_is_read_from_the_final_message() {
        let text = "Fixed steps 1 and 3.\n  Settled: 2 — moved the check to lex.rs, where split \
                    lives now\nNot Settled: here\nSettled: 3 — kept the test name";
        assert_eq!(
            settled_lines(text),
            [
                "Settled: 2 — moved the check to lex.rs, where split lives now",
                "Settled: 3 — kept the test name"
            ]
        );
        assert!(settled_lines("All steps done.").is_empty());
    }

    #[test]
    fn a_deviated_line_from_an_older_builder_is_still_read() {
        let text = "Fixed steps 1 and 3.\n  Deviated: 2 — the function moved to lex.rs\n\
                    Not Deviated: here\nDeviated: 3 — kept the test name";
        assert_eq!(
            settled_lines(text),
            [
                "Deviated: 2 — the function moved to lex.rs",
                "Deviated: 3 — kept the test name"
            ]
        );
    }

    #[test]
    fn feedback_about_shape_ends_with_the_line_that_asks_for_a_new_shape() {
        let mut feedback = "Vasara's structure check failed.".to_string();
        end_with_shape(&mut feedback, true);
        assert_eq!(
            feedback.lines().last(),
            Some(
                "Fix the shape, not the symptom: split by responsibility, don't trim lines or \
                 move code to hide it."
            )
        );
        let mut feedback = "The checks failed.".to_string();
        end_with_shape(&mut feedback, false);
        assert_eq!(feedback, "The checks failed.");
        assert!(names_a_design_rule(
            "Design rule 6: `run` is too long; split it."
        ));
        assert!(!names_a_design_rule("The parser drops the last line."));
        assert!(!names_a_design_rule(
            "`docs/design/architecture.md` isn't updated for the new step."
        ));
    }

    #[test]
    fn the_builders_prompt_says_how_to_report_a_problem() {
        let prompt = prompt(true);
        assert!(prompt.contains(&report_problems(Reports::Line)), "{prompt}");
    }

    #[test]
    fn the_builder_asks_only_on_a_line_of_its_own() {
        let ask = |text: &str| builder_question(&json!({ "result": text }));
        assert_eq!(
            ask("Stuck.\nPAJA-QUESTION: A or B? I'd pick A.\nThanks").as_deref(),
            Some("A or B? I'd pick A.\nThanks")
        );
        assert_eq!(ask("PAJA-QUESTION: Which?").as_deref(), Some("Which?"));
        assert_eq!(ask("Done. No PAJA-QUESTION: here."), None);
        assert_eq!(ask("PAJA-QUESTION:   \n"), None);
        assert_eq!(builder_question(&json!({})), None);
    }

    #[test]
    fn the_builders_account_holds_its_result_and_its_question() {
        let account = |text: &str| builder_account(&json!({ "result": text }));
        assert_eq!(
            account("Built it.\n").as_deref(),
            Some("## Result\n\nBuilt it.")
        );
        assert_eq!(
            account("Stuck on scope.\nPAJA-QUESTION: A or B? I'd pick A.").as_deref(),
            Some("## Result\n\nStuck on scope.\n\n## Question\n\nA or B? I'd pick A.")
        );
        assert_eq!(
            account("PAJA-QUESTION: Which?").as_deref(),
            Some("## Question\n\nWhich?")
        );
        assert_eq!(account("  "), None);
        assert_eq!(builder_account(&json!({})), None);
    }
}
