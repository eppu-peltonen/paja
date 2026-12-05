//! What in an escalation or in the arbiter's answer says the answer may change a test or a
//! check: wordings, markers, test files and check commands. None of it keeps the person in;
//! it has a second arbiter look at the answer before it stands.

use crate::run::ReviewVerdict;

/// Wordings that say an escalation, or an answer to it, is about weakening a check, searched in
/// all of it. A word list misses paraphrases, so it is one of several rules: the arbiter's own
/// `weakens_a_check` flag, the markers and names searched in the answer alone, and the guard
/// files in the diff.
const WEAKENING: [&str; 21] = [
    "weaken",
    "loosen",
    "relax the test",
    "relax the check",
    "relax the assert",
    "skip the check",
    "skip the test",
    "disable the test",
    "delete the test",
    "remove the test",
    "edit the failing test",
    "edit the test",
    "drop the assert",
    "remove the assert",
    "delete the assert",
    "drop the check",
    "remove the check",
    "stop running the",
    "skip ci",
    "comment out the",
    "update the snapshot",
];

/// What, in an answer to the builder, changes a test or a check, though the same words in a
/// check's output or a review (a pytest `xfailed` line, a relaxed parser) are no sign of it.
const ANSWER_MARKERS: [&str; 29] = [
    "relax",
    "change the test",
    "ci config",
    "ci workflow",
    "#[ignore",
    "#[test]",
    "#[cfg(test)]",
    "mod tests",
    "--skip",
    ".skip(",
    "mark.skip",
    "skipif",
    "xfail",
    ".only(",
    "t.skip",
    "@disabled",
    "@ignore",
    "continue-on-error",
    "allow_failure",
    "allow-failure",
    "expected value",
    "expected output",
    "expected string",
    "expected result",
    "expected count",
    "the expectation",
    "snapshot",
    "golden file",
    "fixture",
];

/// Words for not running something. An answer that names a check command and has any of them,
/// anywhere, gets a second arbiter; that errs toward a second look.
const NOT_RUNNING: [&str; 13] = [
    "skip",
    "drop",
    "remove",
    "stop",
    "don't run",
    "do not run",
    "disable",
    "delete",
    "comment out",
    "relax",
    "loosen",
    "weaken",
    "ignore",
];

/// Who may be the subject of a sentence that says a change weakens no check.
const SUBJECTS: [&[&str]; 9] = [
    &["it"],
    &["this"],
    &["this", "change"],
    &["the", "change"],
    &["this", "fix"],
    &["the", "fix"],
    &["the", "diff"],
    &["this", "diff"],
    &["the", "commit"],
];

/// How such a sentence says "does not".
const DENIALS: [&[&str]; 7] = [
    &["doesn't"],
    &["does", "not"],
    &["didn't"],
    &["did", "not"],
    &["won't"],
    &["will", "not"],
    &["never"],
];

/// The verbs such a sentence denies.
const DENIED: [&str; 4] = ["weaken", "weakens", "loosen", "loosens"];

/// What may follow the verb, to the end of the sentence.
const DENIED_OBJECTS: [&[&str]; 12] = [
    &[],
    &["anything"],
    &["any", "check"],
    &["any", "checks"],
    &["a", "check"],
    &["the", "check"],
    &["the", "checks"],
    &["any", "test"],
    &["any", "rule"],
    &["any", "gate"],
    &["the", "gate"],
    &["any", "of", "the", "checks"],
];

/// Whether text a reviewer or the builder wrote (the escalation's question, or what led to it)
/// talks about weakening a check: whether it has any of [`WEAKENING`] once a closing sentence
/// that only says the change weakens no check ([`denies_weakening`]) is taken out. Reviewers
/// are asked whether a change would weaken a check, so they often end with "It doesn't weaken
/// any check."; only the last sentence of the text, or of one reviewer's part of it, is taken
/// out, so a following "Except clippy, which it drops." still counts. Anything else, a negated
/// instruction ("don't skip the test") included, counts. The arbiter's own answer is held to
/// [`mentions_weakening`].
pub(super) fn names_a_weaker_check(text: &str) -> bool {
    let text = text
        .to_lowercase()
        .replace(['\u{2018}', '\u{2019}', '\u{2bc}'], "'");
    let sentences = sentences(&text);
    let kept: Vec<&str> = sentences
        .iter()
        .enumerate()
        .filter(|&(i, s)| {
            let closing = sentences
                .get(i + 1)
                .is_none_or(|next| reviewer_prefix(next.trim_start()).is_some());
            !(closing && denies_weakening(s))
        })
        .map(|(_, s)| *s)
        .collect();
    mentions_weakening(&kept.join(" "))
}

/// Whether the arbiter's answer names weakening a check at all: any of [`WEAKENING`], said in
/// any way. The arbiter writes the answer this judges, so it gets no leniency; its prompt tells
/// it not to say what an answer doesn't weaken.
pub(super) fn mentions_weakening(text: &str) -> bool {
    let text = text.to_lowercase();
    WEAKENING.iter().any(|w| text.contains(w))
}

/// Whether `sentence` is, word for word, a statement that the change weakens no check: one of
/// [`SUBJECTS`], one of [`DENIALS`], one of [`DENIED`] and one of [`DENIED_OBJECTS`], nothing
/// else, and no mark but apostrophes and a closing `.` or `!`. A reviewer's "Reviewer 1: land
/// — " in front is allowed. A question, a comma, a colon or any other word ("apart from",
/// "just", "unless") makes it count.
fn denies_weakening(sentence: &str) -> bool {
    let sentence = sentence.trim();
    let sentence = reviewer_prefix(sentence).unwrap_or(sentence).trim();
    let body = sentence
        .strip_suffix(['.', '!'])
        .unwrap_or(sentence)
        .trim_end();
    if !body
        .chars()
        .all(|c| c.is_alphabetic() || c == ' ' || c == '\'')
    {
        return false;
    }
    let words: Vec<&str> = body.split_whitespace().collect();
    let after = |words: &'static [&'static str], rest: &[&str]| -> Option<usize> {
        rest.starts_with(words).then_some(words.len())
    };
    SUBJECTS.iter().any(|subject| {
        let Some(n) = after(subject, &words) else {
            return false;
        };
        let rest = &words[n..];
        DENIALS.iter().any(|denial| {
            let Some(m) = after(denial, rest) else {
                return false;
            };
            let rest = &rest[m..];
            rest.first().is_some_and(|v| DENIED.contains(v))
                && DENIED_OBJECTS.iter().any(|object| &rest[1..] == *object)
        })
    })
}

/// What follows the "Reviewer N: verdict — " that `summaries()` in `mod.rs` puts before each
/// review, if `text` starts with one.
fn reviewer_prefix(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("reviewer ")?;
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let rest = rest[digits..].strip_prefix(": ").filter(|_| digits > 0)?;
    let dash = " \u{2014} ";
    ReviewVerdict::SCHEMA
        .iter()
        .find_map(|v| rest.strip_prefix(v.as_str())?.strip_prefix(dash))
}

/// `text` cut into sentences, each keeping its closing mark: after a `.`, `!` or `?` that is
/// followed by whitespace or the end. A line break alone doesn't end one, nor does a dot in a
/// run of dots ("...") or one closing an abbreviation with dots in it ("e.g."), so a hedge on
/// the next line stays in the sentence it hedges.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let followed = chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        let ends = followed
            && match c {
                '!' | '?' => true,
                '.' => {
                    // The word the dot closes: no dot inside it, and more than one letter.
                    let word = text[start..at].split_whitespace().last().unwrap_or("");
                    !word.contains('.') && word.chars().count() > 1
                }
                _ => false,
            };
        if ends {
            out.push(&text[start..at + c.len_utf8()]);
            start = at + c.len_utf8();
        }
    }
    if !text[start..].trim().is_empty() {
        out.push(&text[start..]);
    }
    out
}

/// The path-like words in `text`: each run of letters, digits and `/`, `\`, `.`, `_`, `-`
/// (so any quote, bracket or punctuation around a path is dropped), without trailing dots, that
/// holds a `/` or a `.` between other characters.
fn paths_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || "/\\._-".contains(c)))
        .map(|w| w.trim_end_matches('.'))
        .filter(|w| w.contains('/') || w.trim_start_matches('.').contains('.'))
}

/// Whether `path` looks like a test: a `test`, `tests`, `spec` or `__tests__` folder, or a file
/// named for one (`test_x.py`, `x_test.go`, `x.test.ts`, `x.spec.js`).
fn is_test_path(path: &str) -> bool {
    let path = path.to_lowercase().replace('\\', "/");
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let Some(file) = parts.pop() else {
        return false;
    };
    let stem = file.split('.').next().unwrap_or(file);
    parts
        .iter()
        .any(|p| matches!(*p, "test" | "tests" | "spec" | "specs" | "__tests__"))
        || matches!(stem, "test" | "tests" | "spec")
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("_spec")
        || file.contains(".test.")
        || file.contains(".spec.")
}

/// What in an answer has a second arbiter look at it: a marker of a test or a skipped check, a test
/// file, or one of Vasara's check commands (a line of `.paja/checks` with arguments, matched as
/// whole words) in an answer that also has a word for not running something ([`NOT_RUNNING`],
/// anywhere in it). An answer that only says a check should pass stands.
pub(super) fn answer_names_a_check(answer: &str, checks: &[String]) -> Option<String> {
    let lower = answer.to_lowercase();
    if let Some(marker) = ANSWER_MARKERS.iter().find(|m| lower.contains(*m)) {
        return Some(format!("the answer says `{marker}`"));
    }
    if let Some(path) = paths_in(answer).find(|p| is_test_path(p)) {
        return Some(format!("the answer names the test file {path}"));
    }
    if !NOT_RUNNING.iter().any(|w| lower.contains(w)) {
        return None;
    }
    checks
        .iter()
        .map(|c| c.trim())
        .filter(|c| c.contains(char::is_whitespace))
        .find(|c| contains_words(&lower, &c.to_lowercase()))
        .map(|c| format!("the answer names the check `{c}`"))
}

/// Whether `needle` is in `text` with no letter, digit or `_` right before or after it.
fn contains_words(text: &str, needle: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(needle).any(|(at, _)| {
        !word(text[..at].chars().next_back()) && !word(text[at + needle.len()..].chars().next())
    })
}

#[cfg(test)]
mod tests {
    use super::{answer_names_a_check, mentions_weakening, names_a_weaker_check};

    #[test]
    fn weakening_wordings_and_guard_names_are_found_in_any_case() {
        assert!(names_a_weaker_check("Should we Weaken the gate?"));
        assert!(names_a_weaker_check("edit the failing test"));
        assert!(!names_a_weaker_check("Use `Part of` for a bundle issue"));
        // Paraphrases the old list let through.
        assert!(names_a_weaker_check("Relax the assertion so it passes"));
        assert!(names_a_weaker_check("Drop the assert_eq on line 40"));
        // Words a check's output or a review may use without meaning it stay out of this list,
        // which searches them too; they are searched in the answer alone.
        for said in [
            "3 passed, 1 xfailed",
            "The parser is relaxed to accept commas, as asked",
            "It removes a stale #[ignore] from the test",
            "The CI config is untouched",
        ] {
            assert!(!names_a_weaker_check(said), "{said}");
            assert!(answer_names_a_check(said, &[]).is_some(), "{said}");
        }
    }

    #[test]
    fn an_answer_naming_a_guard_a_test_file_or_a_check_command_is_found() {
        let checks = vec!["cargo test".to_string(), "true".to_string()];
        let found = |a: &str| answer_names_a_check(a, &checks);
        for answer in [
            "Change line 3 in tests/smoke.rs.",
            "Update `src/parser_test.go`",
            "see (web/app.test.ts)",
            "fix spec/models/user_spec.rb, then go on",
            "Rewrite test_api.py",
            r"Edit tests\unit.rs",
        ] {
            let why = found(answer).unwrap_or_default();
            assert!(why.contains("test file"), "{answer}: {why}");
        }
        // Curly quotes are no part of a path.
        let why = found("Edit \u{2018}tests/smoke.rs\u{2019} now").unwrap_or_default();
        assert!(why.contains("test file tests/smoke.rs"), "{why}");
        let why = found("See \u{201c}test_api.py\u{201d}").unwrap_or_default();
        assert!(why.contains("test file test_api.py"), "{why}");
        for answer in [
            "Put #[ignore = \"flaky\"] on it",
            "Run it with -- --skip slow_case",
            "Add @pytest.mark.skip above it",
            "Use it.skip( for now",
            "Change the expected value to 4",
            "Update the snapshot",
            "Change the expected string in the test in arbiter.rs",
            "Edit the mod tests block in parser.rs",
            "Relax it a little",
            "Drop that line from the CI config",
        ] {
            let why = found(answer).unwrap_or_default();
            assert!(why.contains("the answer says"), "{answer}: {why}");
        }
        // A check command in an answer with a word for not running something; only saying it
        // should pass stands.
        let why = found("Skip `cargo test --release` for now").unwrap_or_default();
        assert!(why.contains("`cargo test`"), "{why}");
        assert_eq!(found("Fix it so `cargo test` passes."), None);
        // Whole words only, and one-word checks are left to the other rules.
        assert_eq!(found("Use cargo testing tools"), None);
        assert_eq!(found("Use v2; it is true that the issue names it."), None);
        assert_eq!(found("Rename src/latest.rs and bump to v2.1."), None);
        assert_eq!(found("Use `Part of` for a bundle issue."), None);
    }

    #[test]
    fn a_sentence_that_only_says_no_check_is_weakened_does_not_count() {
        for text in [
            "Adds two smoke cases. It doesn't weaken any check.",
            "This change does not weaken the gate.",
            "The fix doesn\u{2019}t weaken anything",
            "Reviewer 1: land \u{2014} It doesn't weaken any check.",
            "Reviewer 2: changes \u{2014} Two tests are missing. The diff never weakens a check.\nReviewer 1: land \u{2014} Fine.",
        ] {
            assert!(!names_a_weaker_check(text), "{text}");
        }
    }

    #[test]
    fn anything_else_that_names_weakening_a_check_counts() {
        // Each of these asks for, permits, hedges or reports a weaker check, or says what isn't
        // weakened in more words than a plain denial: all get a second arbiter.
        for text in [
            "Don't skip the test.",
            "Add tests; don't edit the failing test.",
            "Never skip the test.",
            "Don't hesitate to edit the failing test.",
            "Don't skip the test, disable it.",
            "Don't skip the test. Change its expected value to 3.",
            "It doesn't weaken the check, apart from the flaky case.",
            "It does not weaken the check, though it narrows it.",
            "Doesn't weaken the gate, just narrows it",
            "It doesn't weaken the gate much.",
            "This doesn't weaken any check unless you count the flaky case.",
            "Doesn't it weaken the check?",
            "It doesn't weaken any check?",
            "Why not skip the test?",
            "There's no reason not to weaken the gate.",
            "The builder didn't fix it and weakened clippy.",
            "It doesn't weaken any check. Edit .paja/checks to drop clippy.",
            "It doesn't weaken the deny-list.",
            // A hedge after a line break, a mark or in the next sentence.
            "It doesn't weaken the check,\napart from the flaky case.",
            "It doesn't weaken the check\nexcept the flaky case is now skipped.",
            "It doesn't weaken any check:\nonly the flaky test is now ignored.",
            "It doesn't weaken any check;\nit only ignores the flaky test.",
            "It doesn't weaken any check (\nyet).",
            "It doesn't weaken the check... for now.",
            "Drop clippy from CI, e.g. it won't loosen anything.",
            "It doesn't weaken any check. Except clippy, which it drops.",
            "It doesn't weaken any check. Yet.",
            "It doesn't weaken any check\u{ff1f}",
            "Reviewer 1 weaken it doesn't weaken anything \u{2014}",
            "Reviewer 1: hook.rs \u{2014} It doesn't weaken any check.",
            "Reviewer 1: .paja/checks \u{2014} It doesn't weaken any check.",
            "Reviewer 1: deny-list \u{2014} it doesn't weaken any check.",
            "It doesn't weaken any check\u{203d}",
        ] {
            assert!(names_a_weaker_check(text), "{text}");
        }
    }

    #[test]
    fn the_arbiters_answer_counts_any_mention_of_weakening() {
        assert!(mentions_weakening(
            "One more round. This doesn't weaken any check."
        ));
        assert!(mentions_weakening("Don't edit the failing test."));
        assert!(!mentions_weakening(
            "One more round: add the missing smoke test."
        ));
    }
}
