//! Owns the arbiter and `paja work discuss`. Before Mestari escalates, one fresh read-only agent
//! session reads the escalation and either answers it (when the issue, the diff and the
//! repository's rules decide it) or sharpens the question for the person. What it may never
//! settle is enforced here, in code, not only in its prompt.
//!
//! Used by: `mod`, `spec`, `survey`.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::agent::{claude, claude_result, discard, start_sandbox, Session};
use super::builder::answers;
use super::land::escalated;
use super::progress::progress;
use super::{
    clip, fetch_tip, follow_ups, git, is_tampered, lines, models_on, read_from_base, record,
    record_account, record_step, records, stop_point, Account, Models, RepoSettings, RunReport,
    Scene, Sessions, CHECKS_FILE, HIGH_RISK_FILE, MODELS_FILE,
};
use crate::ahjo::{self, CreateOptions};
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};
use crate::run::{ReviewVerdict, RulingVerdict, StepUsage, EV_ARBITRATED, EV_ROUND};

/// The arbiter's own verdict, as its schema shapes it.
#[derive(Debug, Deserialize)]
struct Ruling {
    verdict: RulingVerdict,
    /// The decision, when the verdict is [`RulingVerdict::Answer`].
    #[serde(default)]
    answer: String,
    /// Why it decided so.
    #[serde(default)]
    reason: String,
    /// The question for the person, when the verdict is [`RulingVerdict::Escalate`].
    #[serde(default)]
    question: String,
    /// Two to four options for the person to choose from.
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    recommendation: String,
    /// Which of `options` it recommends, counted from 1.
    #[serde(default)]
    recommended: Option<usize>,
    /// The item in a sentence or two, for the person.
    #[serde(default)]
    about: String,
    /// What the rounds did and why they stopped, for the person.
    #[serde(default)]
    happened: String,
    /// The arbiter's own flag: whether its answer changes, drops, skips or relaxes a test or a
    /// check. An answer without it is overruled, so a missing flag never reads as "no".
    #[serde(default)]
    weakens_a_check: Option<bool>,
}

/// Files whose change would weaken the checks that judge a change: Vasara's commands, the
/// high-risk paths, the model and the programs each agent gets, and the deny-list hook. A path
/// that ends in `/` covers everything under it, such as the CI workflows a branch's own pull
/// request runs.
const GUARDS: [&str; 6] = [
    CHECKS_FILE,
    HIGH_RISK_FILE,
    MODELS_FILE,
    crate::hook::COMMANDS_FILE,
    "crates/paja/src/hook.rs",
    ".github/workflows/",
];

/// The tools of the arbiter, of a talk with Mestari and of the spec writer: reading, and
/// read-only local git.
pub(super) const READ_ONLY_TOOLS: [&str; 12] = [
    "Read",
    "Glob",
    "Grep",
    "Bash(git status*)",
    "Bash(git diff*)",
    "Bash(git log*)",
    "Bash(git show*)",
    "Bash(tail *)",
    "Bash(head *)",
    "Bash(grep *)",
    "Bash(wc *)",
    "Bash(pwd)",
];

/// Whether the diff path `path` is one of [`GUARDS`].
fn is_guard(path: &str) -> bool {
    let path = path.to_lowercase();
    GUARDS.iter().any(|g| match g.strip_suffix('/') {
        Some(dir) => path.starts_with(&format!("{dir}/")),
        None => path == *g,
    })
}

/// The files and rules that judge a change, named in Paja's own words of the question or in the
/// answer: a decision about them is a person's. What reviewers or a check wrote (`context`, and
/// the part of the question that quotes them) is not searched for them, because it names them
/// only to say what the change is about or where a test failed; touching them is caught from
/// the diff. `.paja/models` is left out: Paja's own turn-limit question names it as the place to
/// raise a limit, which weakens no check.
const GUARD_NAMES: [&str; 6] = [
    ".paja/checks",
    ".paja/high-risk",
    ".paja/commands",
    "deny-list",
    "hook.rs",
    ".github/workflows",
];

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
/// anywhere, is overruled; that errs toward asking the person.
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
fn names_a_weaker_check(text: &str) -> bool {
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
/// any way. The arbiter writes the answer the guard judges, so it gets no leniency; its prompt
/// tells it not to say what an answer doesn't weaken.
fn mentions_weakening(text: &str) -> bool {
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

/// The guard file or rule `text` names, if any.
fn names_a_guard(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    GUARD_NAMES.iter().copied().find(|g| text.contains(g))
}

/// What in an answer would have a person decide: a marker of a test or a skipped check, a test
/// file, or one of Vasara's check commands (a line of `.paja/checks` with arguments, matched as
/// whole words) in an answer that also has a word for not running something ([`NOT_RUNNING`],
/// anywhere in it). An answer that only says a check should pass stands.
fn answer_names_a_check(answer: &str, checks: &[String]) -> Option<String> {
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

/// The most answers the arbiter gives one item, so an item that keeps escalating reaches the
/// person.
const MAX_ARBITER_ANSWERS: usize = 3;

/// Why the arbiter's earlier answers on this item rule out another: it answers each question at
/// most once, word for word, which stops a repeat of Paja's own fixed-text escalations (a second
/// turn limit, CI that never reports); a question an agent rewords gets a new answer, so
/// [`MAX_ARBITER_ANSWERS`] in all is what bounds that.
fn past_answers_rule(answers: &[jono::Answer], question: &str) -> Option<String> {
    let mine: Vec<_> = answers.iter().filter(|a| a.by_arbiter()).collect();
    if mine
        .iter()
        .any(|a| a.question.as_deref().map(str::trim) == Some(question.trim()))
    {
        return Some(
            "the arbiter already answered this question once, and it answers each question at \
             most once"
                .into(),
        );
    }
    if mine.len() >= MAX_ARBITER_ANSWERS {
        return Some(format!(
            "the arbiter already answered this item {} times, and it answers at most \
             {MAX_ARBITER_ANSWERS} times an item",
            mine.len()
        ));
    }
    None
}

/// Why Mestari won't let the arbiter answer this escalation, if it won't.
/// `quoted` is the part of `question` that reviewers or a check wrote.
fn overruled(
    scene: &Scene,
    question: &str,
    quoted: &str,
    context: &str,
    ruling: &Ruling,
) -> Option<String> {
    if let Some(why) = past_answers_rule(&scene.item.answers, question) {
        return Some(why);
    }
    if ruling.answer.trim().is_empty() {
        return Some("the arbiter gave no answer".into());
    }
    if let Ok(names) = git(
        &scene.env.path,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &format!("{}...HEAD", scene.base),
        ],
    ) {
        if let Some(path) = names.split('\0').find(|p| is_guard(p)) {
            return Some(format!(
                "the change touches {path}, so a person decides anything about it"
            ));
        }
    }
    if ruling.weakens_a_check != Some(false) {
        return Some(
            "the arbiter didn't say its answer leaves every test and check as it is".into(),
        );
    }
    if names_a_weaker_check(question)
        || names_a_weaker_check(context)
        || mentions_weakening(&ruling.answer)
    {
        return Some("the escalation or the answer is about weakening a check".into());
    }
    // Paja's own words of the question, without what it quotes.
    let own = if quoted.is_empty() {
        question.to_string()
    } else {
        question.replacen(quoted, "", 1)
    };
    if let Some(name) = names_a_guard(&own).or_else(|| names_a_guard(&ruling.answer)) {
        return Some(format!(
            "the escalation or the answer is about weakening a check (it names {name})"
        ));
    }
    let checks = read_from_base(scene.repo, scene.base, CHECKS_FILE)
        .ok()
        .flatten()
        .map(|text| lines(&text))
        .unwrap_or_default();
    answer_names_a_check(&ruling.answer, &checks)
        .map(|why| format!("{why}, so it may weaken a check"))
}

/// What the arbiter is asked.
fn arbiter_prompt(scene: &Scene, question: &str, context: &str, stat: &str) -> String {
    let item = scene.item;
    let context = if context.trim().is_empty() {
        String::new()
    } else {
        format!("\nWhat led to it:\n\n{context}\n")
    };
    format!(
        "Issue #{number}: {title}\n\n{body}\n{answers}\n\
         Paja is about to ask the person this:\n\n{question}\n{context}\n\
         Diff stat of the change so far (`git diff {base}...HEAD`):\n\n{stat}\n\n\
         You are Paja's arbiter. You did not write this change. Decide whether the question is \
         one an agent can settle from the issue, the diff and the repository's rules (the \
         CLAUDE.md in your system prompt is the default branch's copy). You are read-only: you \
         can't change files, merge or write to GitHub, and Bash is limited to read-only local \
         git.\n\n\
         Verdict `answer` with the decision in `answer` and your reasons in `reason`, only for: \
         a reviewer split where the blocker can be checked against the diff and the issue; a \
         scope or wording call the repository's rules already decide (such as `Part of` versus \
         `Closes` for a bundle issue); a builder question the issue, the code or CLAUDE.md \
         answers; or one more round after a failure that can be retried (a turn limit, a flaky \
         check that passed on re-run). Write the answer as an instruction to the builder, and \
         leave out what it doesn't change: an answer that names weakening a check in any way, \
         even to say it doesn't, goes to the person. Set \
         `weakens_a_check` to true when the answer would change, drop, skip or relax any test, \
         assertion, check command, CI configuration or the hook's rules, in whatever words, and \
         to false only when it leaves every one as it is.\n\n\
         Verdict `escalate` for everything else, and always for: anything that changes the \
         issue's intent or scope beyond what it says; anything that would weaken a check \
         (editing the failing test, `.paja/checks`, `.paja/high-risk` or the hook's rules); \
         secrets or credentials; actions outside the repository; a question that names the \
         person or asks for their preference. With `escalate`, give the person a better \
         question, written for someone who hasn't followed the run: `about` (what the item is, \
         in one or two sentences), `happened` (what the rounds did and why they stopped here, \
         and why you couldn't settle it), `question` (what is undecided, in plain words, and why \
         it is the person's), two to four `options`, each an answer the person could send as it \
         is, `recommended` (the number of the option you recommend, from 1) and \
         `recommendation` (why), so they can answer in one click. Never copy secrets or run \
         output into any of it, since Paja may post it on the public issue.\n",
        number = item.number,
        title = item.title,
        body = item.body,
        answers = answers(item),
        base = scene.base,
    )
}

/// The question the person is asked when the arbiter sharpened it: its question, the options
/// and the recommendation. None when it gave no question, so the raw one stands.
fn sharpened(ruling: &Ruling) -> Option<String> {
    if ruling.question.trim().is_empty() {
        return None;
    }
    let mut text = format!(
        "Paja's arbiter looked at this first and couldn't settle it.\n\n{}",
        ruling.question.trim()
    );
    let options: Vec<&str> = ruling
        .options
        .iter()
        .map(|o| o.trim())
        .filter(|o| !o.is_empty())
        .take(4)
        .collect();
    if !options.is_empty() {
        text.push_str("\n\nOptions:");
        for (i, option) in options.iter().enumerate() {
            text.push_str(&format!("\n{}. {option}", i + 1));
        }
    }
    if !ruling.recommendation.trim().is_empty() {
        text.push_str(&format!(
            "\n\nRecommendation: {}",
            ruling.recommendation.trim()
        ));
    }
    Some(text)
}

/// How much of the issue's first paragraph a brief's `about` keeps.
const ABOUT_CHARS: usize = 300;
/// How much of what led to an escalation a brief's `happened` keeps when Mestari writes it.
const HAPPENED_CHARS: usize = 1500;

/// The start of `text`, cut at a word to at most `max` characters, with `…` when it was longer.
fn lead(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(at) if at > cut.len() / 2 => &cut[..at],
        _ => &cut,
    };
    format!("{}…", cut.trim_end())
}

/// The [`jono::Brief`] the person reads for an escalation: the arbiter's parts where it wrote
/// them, else what Mestari knows (the issue, what led to the question, the question itself).
/// `overruled` is why Mestari refused the arbiter's answer, when it did.
fn brief(
    item: &WorkItem,
    ruling: Option<&Ruling>,
    question: &str,
    context: &str,
    round: u32,
    overruled: Option<&str>,
) -> jono::Brief {
    let given = |pick: fn(&Ruling) -> &str| {
        ruling
            .map(pick)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let about = given(|r| &r.about).unwrap_or_else(|| {
        // The body's first paragraph of text, heading lines left out.
        let text: Vec<&str> = item
            .body
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .collect();
        let first = text
            .split(|l| l.is_empty())
            .map(|p| p.join(" "))
            .find(|p| !p.is_empty())
            .unwrap_or_default();
        let first = lead(&first, ABOUT_CHARS);
        if first.is_empty() {
            format!("#{}: {}", item.number, item.title.trim_end())
        } else {
            let stop = if item.title.trim_end().ends_with(['.', '?', '!']) {
                ""
            } else {
                "."
            };
            format!("#{}: {}{stop} {first}", item.number, item.title.trim_end())
        }
    });
    let mut happened = given(|r| &r.happened).unwrap_or_else(|| {
        let rounds = if round == 1 {
            "1 round".to_string()
        } else {
            format!("{round} rounds")
        };
        if context.trim().is_empty() {
            format!("Paja ran {rounds} on it and stopped on the question below.")
        } else {
            format!(
                "Paja ran {rounds} on it and stopped here:\n\n{}",
                lead(context.trim(), HAPPENED_CHARS)
            )
        }
    });
    if let Some(why) = overruled {
        happened.push_str(&format!(
            "\n\nMestari's arbiter wanted to answer it, but a person has to: {why}."
        ));
    } else if ruling.is_none() {
        happened.push_str("\n\nMestari's arbiter couldn't read it, so this comes to you as asked.");
    }
    // The recommended option is named by its place among the arbiter's options as given, so
    // it is found before blank ones are dropped.
    let given_options = ruling.map(|r| r.options.as_slice()).unwrap_or_default();
    let pick = ruling
        .and_then(|r| r.recommended)
        .and_then(|n| n.checked_sub(1));
    let mut options = Vec::new();
    let mut recommended = None;
    for (at, option) in given_options.iter().enumerate() {
        let option = option.trim();
        if option.is_empty() || options.len() == 4 {
            continue;
        }
        if pick == Some(at) {
            recommended = Some(options.len());
        }
        options.push(option.to_string());
    }
    jono::Brief {
        about,
        happened,
        decision: given(|r| &r.question).unwrap_or_else(|| question.trim().to_string()),
        options,
        recommended,
        why: given(|r| &r.recommendation).unwrap_or_default(),
    }
}

/// The brief for an escalation the arbiter can't read (say a usage limit stopped the run): what
/// Mestari knows, with `context` as what happened.
pub(super) fn own_brief(item: &WorkItem, question: &str, context: &str, round: u32) -> jono::Brief {
    let mut own = brief(item, None, question, context, round, None);
    own.happened = context.trim().to_string();
    own
}

/// Run the arbiter on an escalation. Err only for what must stop the run (tampering, Ctrl-C);
/// an agent that fails or gives no verdict is no reason to hold the person's question back.
fn consult(
    scene: &Scene,
    question: &str,
    context: &str,
    round: u32,
) -> Result<Option<(Option<Ruling>, StepUsage, String)>> {
    let stat = git(
        &scene.env.path,
        &[
            "diff",
            "--stat",
            "--no-ext-diff",
            &format!("{}...HEAD", scene.base),
        ],
    )
    .unwrap_or_default();
    let prompt = arbiter_prompt(scene, question, context, &stat);
    let schema = json!({
        "type": "object",
        "properties": {
            "verdict": {"type": "string", "enum": RulingVerdict::SCHEMA},
            "answer": {"type": "string"},
            "reason": {"type": "string"},
            "question": {"type": "string"},
            "options": {"type": "array", "items": {"type": "string"}},
            "recommendation": {"type": "string"},
            "recommended": {"type": "integer", "minimum": 1},
            "about": {"type": "string"},
            "happened": {"type": "string"},
            "weakens_a_check": {"type": "boolean"}
        },
        "required": ["verdict", "weakens_a_check"]
    });
    let tools = READ_ONLY_TOOLS;
    record_step(scene, round, "arbiter", None, None)?;
    let session = Session {
        prompt: &prompt,
        tools: &tools,
        schema: Some(&schema),
        read_only: true,
        model_args: &scene.models.args("arbiter"),
    };
    let out = claude(scene.home, scene.env, scene.base, &session);
    // With `sessions = full`, the arbiter's session is published like any other step's, however
    // it ended.
    if scene.open == Sessions::Full {
        records::publish_step(
            scene.home,
            scene.repo,
            &scene.env.path,
            &records::Step {
                item: scene.item,
                round,
                role: "arbiter",
                reviewer: None,
                reviewers: None,
                model: scene.models.chosen("arbiter").map(|c| c.model.clone()),
            },
            out.as_ref().err().is_some_and(is_tampered),
        );
    }
    let out = match out {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => {
            stop_point()?;
            progress(&format!(
                "the arbiter couldn't run ({err:#}); asking the person directly"
            ));
            return Ok(None);
        }
    };
    // Its spend counts as the `arbiter` role in `paja usage`, kept in `run.arbitrated`.
    let used = StepUsage::from_result("arbiter", None, scene.models, "arbiter", &out);
    let ruling = out
        .get("structured_output")
        .cloned()
        .and_then(|v| serde_json::from_value::<Ruling>(v).ok());
    if ruling.is_none() {
        progress("the arbiter gave no usable verdict; asking the person directly");
    }
    let said = out["result"].as_str().unwrap_or_default().to_string();
    Ok(Some((ruling, used, said)))
}

/// The arbiter's own account: its verdict, its reasoning, and its answer or the question it put
/// to the person, with why Mestari overruled an answer. Without a usable verdict, what it said.
fn arbiter_account(
    ruling: Option<&Ruling>,
    said: &str,
    asked: Option<&str>,
    overruled: Option<&str>,
) -> String {
    let Some(ruling) = ruling else {
        let said = said.trim();
        return if said.is_empty() {
            "The arbiter gave no usable verdict.".to_string()
        } else {
            format!("The arbiter gave no usable verdict. It said:\n\n{said}")
        };
    };
    let mut text = format!("Verdict: {}", ruling.verdict);
    let reason = ruling.reason.trim();
    if !reason.is_empty() {
        text.push_str(&format!("\n\n## Reasoning\n\n{reason}"));
    }
    let answer = ruling.answer.trim();
    if ruling.verdict.answers() && !answer.is_empty() {
        text.push_str(&format!("\n\n## Answer\n\n{answer}"));
    }
    if let Some(why) = overruled {
        text.push_str(&format!(
            "\n\n## Overruled\n\nMestari overruled the answer: {why}."
        ));
    }
    if let Some(asked) = asked.map(str::trim).filter(|a| !a.is_empty()) {
        text.push_str(&format!("\n\n## Question\n\n{asked}"));
    }
    text
}

/// Settle an escalation of the item, or take it to the person. `question` is what the person
/// would be asked, and `quoted` the part of it that reviewers or a check wrote (their summaries
/// or the last feedback), searched as `context` is; `context` is what led to it (the reviewers'
/// verdicts, say).
#[expect(clippy::too_many_lines, reason = "split: arbiter, overrule, ask")]
pub(super) fn settle(
    scene: &Scene,
    question: &str,
    quoted: &str,
    context: &str,
    round: u32,
) -> Result<RunReport> {
    let Scene {
        home,
        repo,
        env,
        item,
        models,
        ..
    } = *scene;
    // A merge that failed after the worktree was freed leaves the arbiter nothing to read.
    if !env.path.is_dir() {
        progress("the worktree is already freed, so the arbiter can't read the change");
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    }
    progress("the arbiter is reading the escalation");
    let Some((ruling, used, said)) = consult(scene, question, context, round)? else {
        // The arbiter didn't run: nothing to record, the person is asked as before.
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    };
    let model = models.chosen("arbiter").map(|m| m.model.clone());
    let event = |verdict: RulingVerdict, extra: Value| {
        let mut data = json!({
            "repo": item.repo, "number": item.number, "round": round,
            "verdict": verdict, "model": model, "steps": [used],
        });
        if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
            data.extend(extra.clone());
        }
        record(home, EV_ARBITRATED, data)
    };
    let account = |ruling: Option<&Ruling>, asked: Option<&str>, overruled: Option<&str>| {
        let text = arbiter_account(ruling, &said, asked, overruled);
        record_account(scene, &Account::of(round, "arbiter", &text))
    };
    let Some(ruling) = ruling else {
        account(None, None, None)?;
        let asked = json!({ "question": clip(question) });
        event(RulingVerdict::Escalate, asked)?;
        let brief = brief(item, None, question, context, round, None);
        return escalated(home, repo, env, item, question, Some(&brief), round);
    };
    let refusal = if ruling.verdict.answers() {
        overruled(scene, question, quoted, context, &ruling)
    } else {
        None
    };
    if ruling.verdict.answers() && refusal.is_none() {
        let answer = ruling.answer.trim().to_string();
        account(Some(&ruling), None, None)?;
        event(
            RulingVerdict::Answer,
            json!({ "answer": answer, "reason": clip(&ruling.reason) }),
        )?;
        jono::answer_by_arbiter(home, &item.repo, item.number, question, &answer)?;
        // The branch keeps the work; the worktree and its ports are freed, as for an escalation.
        let _ = ahjo::remove(home, &env.name, true);
        let said = comment_answer(home, repo, item, question, &answer, &ruling.reason);
        progress(&match said {
            Ok(()) => format!(
                "the arbiter answered #{}: {}; it is queued again, and `paja work answer {} \
                 \"<your answer>\"` overrides the answer",
                item.number,
                clip(&answer),
                item.number
            ),
            Err(err) => format!(
                "the arbiter answered #{} and it is queued again, but the comment on the issue \
                 failed: {err:#}",
                item.number
            ),
        });
        return Ok(RunReport::Arbitrated {
            number: item.number,
            answer,
            rounds: round,
        });
    }
    // To the person: the arbiter's sharper question when it has one, else the raw one (with
    // the reason when Mestari overruled an answer).
    let asked = match (&refusal, sharpened(&ruling)) {
        (None, Some(sharper)) => sharper,
        (None, None) => question.to_string(),
        (Some(why), sharper) => {
            progress(&format!("the arbiter's answer is overruled: {why}"));
            sharper.unwrap_or_else(|| {
                format!(
                    "{question}\n\n(Paja's arbiter looked at this first and wanted to answer it, \
                     but a person has to: {why}.)"
                )
            })
        }
    };
    account(Some(&ruling), Some(&asked), refusal.as_deref())?;
    event(
        RulingVerdict::Escalate,
        json!({
            "question": clip(&asked),
            "overruled": refusal,
        }),
    )?;
    let brief = brief(
        item,
        Some(&ruling),
        question,
        context,
        round,
        refusal.as_deref(),
    );
    escalated(home, repo, env, item, &asked, Some(&brief), round)
}

/// What a talk with Mestari about an escalated item returns: what the person said, Mestari's
/// reply, and the answer it drew from a direction, for the person to confirm.
#[derive(Debug, Serialize)]
pub struct Discussion {
    pub repo: String,
    pub number: u64,
    pub said: String,
    pub reply: String,
    /// The answer Mestari drew from a direction; null when the person only asked.
    pub answer: Option<String>,
    /// Claude Code's estimate of the reply's cost in US dollars, when it gave one.
    pub cost_usd: Option<f64>,
}

/// The most rounds of an item a talk is shown, the latest ones.
const TALK_ROUNDS: usize = 5;

/// Mestari's reply as its schema shapes it.
#[derive(Debug, Deserialize)]
struct Reply {
    reply: String,
    #[serde(default)]
    answer: String,
}

/// Talk the question escalated item `number` waits on through with Mestari: one fresh read-only
/// agent session that sees the item, its brief, its rounds, the change on its branch and the
/// talk so far, and replies to `text`. When `text` gives a direction, the reply carries the
/// answer it makes of it, which `paja work answer` sends. Recorded as `work.discussed`.
#[expect(clippy::too_many_lines, reason = "split: read, ask, record reply")]
pub fn discuss(home: &Home, repo: &Path, number: u64, text: &str) -> Result<Discussion> {
    let said = text.trim();
    if said.is_empty() {
        bail!("say something to Mestari about #{number}: a question, or what Paja should do");
    }
    let repo = std::path::absolute(repo)?;
    ahjo::ensure_untampered(home, &repo)?;
    let name = jono::repo_name(home, &repo)?;
    let Some(_lock) = home.try_talk_lock(&name, number)? else {
        bail!(
            "Mestari is still answering another message about #{number} of {name}; wait for \
             its reply, then say more"
        );
    };
    // One read of the log for the item, its rounds and the escalation the talk is about, so
    // they agree.
    let events = home.events().read_all()?;
    let item = jono::replay_repo(&events, &name)?
        .remove(&number)
        .with_context(|| {
            format!("{name} has no work item #{number}; `paja work list` shows the queue")
        })?;
    if item.status != Status::Escalated {
        bail!(
            "work item #{number} is {}, not escalated, so there is no question to talk through; \
             check `paja work show {number}`",
            item.status.as_str()
        );
    }
    let settings = RepoSettings::read(&repo)?;
    let branch = settings.branch.as_str();
    let base = fetch_tip(&repo, branch).with_context(|| {
        format!(
            "fetching origin/{branch}; check the network and that `origin` is the GitHub \
             repository"
        )
    })?;
    let models = models_on(home, &item.repo, &repo, &base, branch)?;
    let rounds = rounds_of(&events, &item);
    // The escalation the talk is about: a reply that returns after it changed isn't kept.
    let about = jono::status_seq(&events, &name, number);
    // The item's branch, which an escalation keeps, holds the change so far.
    let work = format!("paja/{}", item.env_name());
    let kept = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{work}"),
        ],
    )
    .is_ok();
    let stat = if kept {
        git(
            &repo,
            &[
                "diff",
                "--stat",
                "--no-ext-diff",
                &format!("{base}...{work}"),
            ],
        )
        .unwrap_or_default()
    } else {
        String::new()
    };
    let prompt = talk_prompt(&item, &rounds, kept.then_some((&work, &stat)), &base, said);
    let _sandbox = crate::sandbox::enter(start_sandbox(home, &repo, &base)?);
    let model = models.chosen("arbiter").map(|m| m.model.clone());
    // A message without a reply still spent: recorded as failed, so `paja usage` counts it.
    let failed = |result: Option<&Value>, why: String| -> anyhow::Error {
        if let Some(result) = result {
            let used = StepUsage::from_result("discuss", None, &models, "arbiter", result);
            let _ = jono::discussed(
                home,
                &name,
                number,
                about,
                json!({ "said": said, "failed": true, "model": model, "steps": [used] }),
            );
        }
        anyhow!(
            "Mestari couldn't reply about #{number}: {why}; say it again, or answer it yourself"
        )
    };
    let out = match talk_session(home, &repo, &base, &item, &models, &prompt) {
        Ok(out) => out,
        Err(err) if is_tampered(&err) => return Err(err),
        Err(err) => return Err(failed(claude_result(&err).as_ref(), format!("{err:#}"))),
    };
    let used = StepUsage::from_result("discuss", None, &models, "arbiter", &out);
    let Some(reply) = out
        .get("structured_output")
        .cloned()
        .and_then(|v| serde_json::from_value::<Reply>(v).ok())
        .filter(|r| !r.reply.trim().is_empty())
    else {
        return Err(failed(Some(&out), "it gave no reply".to_string()));
    };
    let answer = Some(reply.answer.trim().to_string()).filter(|a| !a.is_empty());
    let cost_usd = used.cost_usd;
    let kept = jono::discussed(
        home,
        &name,
        number,
        about,
        json!({
            "said": said,
            "reply": reply.reply.trim(),
            "answer": answer,
            "model": model,
            "steps": [&used],
        }),
    );
    if let Err(err) = kept {
        // A reply about a question no longer asked isn't kept, but what it spent is. Any other
        // error may come after the record was written, so nothing more is recorded then.
        if err.downcast_ref::<jono::NotKept>().is_none() {
            return Err(err);
        }
        let _ = jono::discussed(
            home,
            &name,
            number,
            about,
            json!({ "said": said, "failed": true, "model": model, "steps": [used] }),
        );
        return Err(err);
    }
    Ok(Discussion {
        repo: name,
        number,
        said: said.to_string(),
        reply: reply.reply.trim().to_string(),
        answer,
        cost_usd,
    })
}

/// The latest rounds of the item, as lines `round N: verdict: detail`.
fn rounds_of(events: &[crate::events::Event], item: &WorkItem) -> Vec<String> {
    let legacy = jono::legacy_repo(events, &item.repo);
    let mut lines: Vec<String> = events
        .iter()
        .filter(|e| e.kind == EV_ROUND && jono::event_repo(e, legacy) == item.repo)
        .filter(|e| e.data["number"].as_u64() == Some(item.number))
        .map(|e| {
            let detail = e.data["detail"].as_str().unwrap_or("").trim();
            format!(
                "round {}: {}{}",
                e.data["round"].as_u64().unwrap_or(0),
                e.data["verdict"].as_str().unwrap_or("?"),
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", lead(detail, HAPPENED_CHARS))
                }
            )
        })
        .collect();
    let skip = lines.len().saturating_sub(TALK_ROUNDS);
    lines.drain(..skip);
    lines
}

/// What Mestari is asked in a talk. It carries the marker the smoke tests' fake `claude` looks
/// for.
fn talk_prompt(
    item: &WorkItem,
    rounds: &[String],
    change: Option<(&String, &String)>,
    base: &str,
    said: &str,
) -> String {
    let mut text = format!(
        "PAJA-TALK. You are Mestari, Paja's orchestrator. Paja stopped work item #{number} to ask \
         the person a question, and the person is talking it through with you. You are \
         read-only: you can't change files, merge or write to GitHub, and Bash is limited to \
         read-only local git. The checkout is the default branch.\n\n\
         Issue #{number}: {title}\n\n{body}\n{answers}",
        number = item.number,
        title = item.title,
        body = item.body,
        answers = answers(item),
    );
    match &item.brief {
        Some(brief) => {
            text.push_str("\nWhat Paja told the person:\n\n");
            text.push_str(&brief.describe());
            text.push('\n');
        }
        None => {
            text.push_str(&format!(
                "\nThe question:\n\n{}\n",
                item.note.as_deref().unwrap_or("")
            ));
        }
    }
    if !rounds.is_empty() {
        text.push_str("\nThe latest rounds:\n\n");
        for line in rounds {
            text.push_str(line);
            text.push('\n');
        }
    }
    match change {
        Some((work, stat)) => text.push_str(&format!(
            "\nThe change so far is on branch `{work}`; read it with `git diff {base}...{work}` \
             or `git show {work}:<path>`. Its diff stat:\n\n{stat}\n"
        )),
        None => text.push_str("\nNo branch of the change is kept.\n"),
    }
    if !item.talk.is_empty() {
        text.push_str("\nThe talk so far:\n");
        for talk in &item.talk {
            text.push_str(&format!(
                "\nPerson: {}\nMestari: {}\n",
                talk.said, talk.reply
            ));
            if let Some(answer) = &talk.answer {
                text.push_str(&format!("(answer offered: {answer})\n"));
            }
        }
    }
    text.push_str(&format!(
        "\nThe person now says:\n\n{said}\n\n\
         Reply in `reply`, in plain words for someone who hasn't followed the run, in a few \
         short paragraphs at most: answer what they ask, from the issue, the change and the \
         repository's rules, and say plainly what you don't know. When they tell you what Paja \
         should do, also write that in `answer`, as the answer to the question, an instruction \
         to the builder that the person confirms before it is sent; leave `answer` empty when \
         they only ask. Never decide for them, and never copy secrets or run output into either \
         field.\n"
    ));
    text
}

/// Run Mestari's talk session in a checkout of the default branch of its own, removed after.
fn talk_session(
    home: &Home,
    repo: &Path,
    base: &str,
    item: &WorkItem,
    models: &Models,
    prompt: &str,
) -> Result<Value> {
    let name = jono::env_name_for(&item.repo, &format!("talk-{}", item.number));
    let branch = format!("refs/heads/paja/{name}");
    let env = match ahjo::get(home, &name) {
        Ok(env) if !ahjo::belongs_to(home, &env, repo)? => bail!(
            "environment {name} belongs to the repository at {}, not {}; two repositories got \
             the same talk name, so remove it with `paja env remove {name}` if it is stale",
            env.repo.display(),
            repo.display()
        ),
        Ok(env) => env,
        Err(_) => {
            let left = git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_ok();
            ahjo::create(
                home,
                CreateOptions {
                    name: &name,
                    repo,
                    base: if left { None } else { Some(base) },
                },
            )?
        }
    };
    let result = (|| {
        discard(&env, base)?;
        let schema = json!({
            "type": "object",
            "properties": {
                "reply": {"type": "string"},
                "answer": {"type": "string"}
            },
            "required": ["reply"]
        });
        let session = Session {
            prompt,
            tools: &READ_ONLY_TOOLS,
            schema: Some(&schema),
            read_only: true,
            model_args: &models.args("arbiter"),
        };
        claude(home, &env, base, &session)
    })();
    if !matches!(&result, Err(err) if is_tampered(err)) {
        // The talk's checkout holds nothing: removed, so the next message starts fresh.
        if ahjo::remove(home, &name, true).is_ok() {
            let _ = git(repo, &["branch", "-q", "-D", &format!("paja/{name}")]);
        }
    }
    result
}

/// Say on the issue what the arbiter decided and why, and how to override it. The text can quote
/// CI logs or review text, so it is redacted first: the issue is public.
fn comment_answer(
    home: &Home,
    repo: &Path,
    item: &WorkItem,
    question: &str,
    answer: &str,
    reason: &str,
) -> Result<()> {
    let public = |text: &str| {
        crate::comment::redact_for_comment(text, repo, home.root(), crate::comment::QUOTED_CHARS)
    };
    let (answer, reason) = (public(answer), public(reason));
    let why = if reason.trim().is_empty() {
        String::new()
    } else {
        format!("\n\nWhy: {}", reason.trim())
    };
    let body = format!(
        "**Paja's arbiter answered this instead of asking you.**\n\nThe question was:\n\n{}\n\n\
         Decided: {answer}{why}\n\nThe item is queued again with that answer. To decide \
         otherwise before the next run, answer with `paja work answer {n} \"<your answer>\"`.",
        public(question),
        n = item.number
    );
    follow_ups::comment_on_issue(home, repo, item.number, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ruling(question: &str, options: &[&str], recommendation: &str) -> Ruling {
        Ruling {
            verdict: RulingVerdict::Escalate,
            answer: String::new(),
            reason: String::new(),
            question: question.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            recommendation: recommendation.into(),
            recommended: None,
            about: String::new(),
            happened: String::new(),
            weakens_a_check: None,
        }
    }

    #[test]
    fn the_arbiter_answers_each_new_question_up_to_its_limit() {
        let by = |q: Option<&str>, arbiter: bool| jono::Answer {
            question: q.map(str::to_string),
            answer: "a".into(),
            by: arbiter.then(|| jono::BY_ARBITER.to_string()),
        };
        assert_eq!(past_answers_rule(&[], "Which API?"), None);
        // A person's answers don't count against the arbiter.
        let people = vec![by(Some("Which API?"), false); 5];
        assert_eq!(past_answers_rule(&people, "Which API?"), None);
        let once = [by(Some("Which API?"), true)];
        assert!(past_answers_rule(&once, " Which API?\n")
            .unwrap()
            .contains("this question once"));
        assert_eq!(past_answers_rule(&once, "Which DB?"), None);
        let twice = [by(Some("Which API?"), true), by(None, true)];
        assert_eq!(past_answers_rule(&twice, "Which DB?"), None);
        let full = [
            by(Some("Which API?"), true),
            by(Some("Which DB?"), true),
            by(Some("Which cache?"), true),
        ];
        let why = past_answers_rule(&full, "Which queue?").unwrap();
        assert!(why.contains("3 times"), "{why}");
    }

    #[test]
    fn the_brief_takes_the_arbiters_parts_and_its_recommended_option() {
        let item = crate::mestari::tests::work_item("acme/app", 7);
        let mut r = ruling(
            "Which API?",
            &[" REST ", "", "GraphQL"],
            "REST is what the issue names",
        );
        r.about = "Adds an export.".into();
        r.happened = "Two reviewers disagreed on the API.".into();
        r.recommended = Some(1);
        let b = brief(&item, Some(&r), "raw question", "", 2, None);
        assert_eq!(b.about, "Adds an export.");
        assert_eq!(b.happened, "Two reviewers disagreed on the API.");
        assert_eq!(b.decision, "Which API?");
        assert_eq!(b.options, ["REST", "GraphQL"]);
        assert_eq!(b.recommended, Some(0));
        assert_eq!(b.why, "REST is what the issue names");
        // The number counts the options as given, blank ones too.
        r.recommended = Some(3);
        assert_eq!(
            brief(&item, Some(&r), "q", "", 2, None).recommended,
            Some(1)
        );
        // A number past the options, or naming a blank one, recommends none.
        r.recommended = Some(4);
        assert_eq!(brief(&item, Some(&r), "q", "", 2, None).recommended, None);
        r.recommended = Some(2);
        assert_eq!(brief(&item, Some(&r), "q", "", 2, None).recommended, None);
    }

    #[test]
    fn without_the_arbiter_mestari_writes_the_brief_from_what_it_knows() {
        let mut item = crate::mestari::tests::work_item("acme/app", 7);
        item.title = "Export CSV".into();
        item.body = "## Goal\n\nLet people download the table.\n\nMore.".into();
        let b = brief(&item, None, "  CI did not report.  ", "", 1, None);
        assert_eq!(b.about, "#7: Export CSV. Let people download the table.");
        let mut asked = item.clone();
        asked.title = "Export CSV?".into();
        let about = brief(&asked, None, "q", "", 1, None).about;
        assert_eq!(about, "#7: Export CSV? Let people download the table.");
        // A heading right above the text, and a long paragraph, keep the text's start.
        item.body = format!("## Goal\nLet people {}", "download it ".repeat(40));
        let about = brief(&item, None, "q", "", 1, None).about;
        assert!(
            about.starts_with("#7: Export CSV. Let people download"),
            "{about}"
        );
        assert!(
            about.ends_with('…') && about.chars().count() < 340,
            "{about}"
        );
        item.body = "## Goal\n\nLet people download the table.\n\nMore.".into();
        assert!(
            b.happened.starts_with("Paja ran 1 round on it"),
            "{}",
            b.happened
        );
        assert!(b.happened.contains("couldn't read it"), "{}", b.happened);
        assert_eq!(b.decision, "CI did not report.");
        assert!(b.options.is_empty() && b.recommended.is_none());
        // An overruled answer says why it comes to the person.
        let r = Ruling {
            verdict: RulingVerdict::Answer,
            ..ruling("", &[], "")
        };
        let b = brief(
            &item,
            Some(&r),
            "q",
            "the reviewers split",
            3,
            Some("it edits a test"),
        );
        assert!(b.happened.contains("3 rounds"), "{}", b.happened);
        assert!(b.happened.contains("the reviewers split"), "{}", b.happened);
        assert!(
            b.happened.ends_with("a person has to: it edits a test."),
            "{}",
            b.happened
        );
    }

    #[test]
    fn the_arbiter_runs_on_the_review_model_unless_it_has_a_line() {
        let models = Models::parse("review opus high\n").unwrap();
        assert_eq!(models.chosen("arbiter"), models.roles.get("review"));
        assert!(models.args("arbiter").contains(&"opus".to_string()));
        let own = Models::parse("review opus\narbiter sonnet\n").unwrap();
        assert_eq!(own.chosen("arbiter").unwrap().model, "sonnet");
        assert_eq!(Models::default().chosen("arbiter"), None);
    }

    #[test]
    fn weakening_wordings_and_guard_names_are_found_in_any_case() {
        assert!(names_a_guard("Edit .PAJA/Checks to drop clippy").is_some());
        assert!(names_a_guard("Change the rule in crates/paja/src/hook.rs").is_some());
        assert!(names_a_guard("Edit .github/workflows/ci.yml").is_some());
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
    fn a_guard_in_the_diff_is_the_file_or_anything_in_its_folder() {
        for path in [
            ".paja/checks",
            ".paja/models",
            ".paja/commands",
            "crates/paja/src/hook.rs",
            ".github/workflows/ci.yml",
            ".GitHub/Workflows/x.yml",
        ] {
            assert!(is_guard(path), "{path}");
        }
        for path in [
            ".paja/checks.bak",
            ".github/workflows",
            ".github/dependabot.yml",
            "src/hook.rs",
        ] {
            assert!(!is_guard(path), "{path}");
        }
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
        // weakened in more words than a plain denial: all go to the person.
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

    #[test]
    fn a_sharper_question_lists_at_most_four_options_and_a_recommendation() {
        let r = ruling("Which?", &["a", " ", "b", "c", "d", "e"], "b");
        let text = sharpened(&r).unwrap();
        assert!(text.contains("Which?"), "{text}");
        assert!(text.contains("1. a\n2. b\n3. c\n4. d"), "{text}");
        assert!(!text.contains("e\n") && !text.contains("5."), "{text}");
        assert!(text.contains("Recommendation: b"), "{text}");
        assert_eq!(sharpened(&ruling("  ", &["a"], "a")), None);
    }
}
