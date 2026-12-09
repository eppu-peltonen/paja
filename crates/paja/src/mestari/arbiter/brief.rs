//! The brief the person reads for an escalation: the arbiter's parts where it wrote them, else
//! what Mestari knows.

use super::Ruling;
use crate::jono::{self, WorkItem};

/// How much of the issue's first paragraph a brief's `about` keeps.
const ABOUT_CHARS: usize = 300;
/// How much of what led to an escalation a brief's `happened` keeps when Mestari writes it.
pub(super) const HAPPENED_CHARS: usize = 1500;

/// The start of `text`, cut at a word to at most `max` characters, with `…` when it was longer.
pub(super) fn lead(text: &str, max: usize) -> String {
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
pub(super) fn brief(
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
            "\n\nMestari couldn't let the arbiters' answer stand, so a person decides: {why}."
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
pub(in crate::mestari) fn own_brief(
    item: &WorkItem,
    question: &str,
    context: &str,
    round: u32,
) -> jono::Brief {
    let mut own = brief(item, None, question, context, round, None);
    own.happened = context.trim().to_string();
    own
}
