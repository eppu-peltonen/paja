//! Dependencies between issues: the `Depends on #N` lines Jono reads from an issue's body,
//! whether a dependency outside the queue is still open, and what the queued items that wait on
//! open ones are told.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;

use super::{list, Status, WorkItem};
use crate::forge::{Forge, IssueState};
use crate::home::Home;

/// The issues an issue's body says it depends on: every `#N` on a line that starts with
/// `Depends on` or `Blocked by` (any case, after optional quote, list or number markers and
/// bold), for example `Depends on #12, #14`. Lines inside fenced code blocks don't count, and
/// neither does a reference to another repository (`other/repo#12`), which Jono can't check.
/// An issue never depends on itself.
pub fn dependencies(number: u64, body: &str) -> Vec<u64> {
    let mut found = BTreeSet::new();
    for line in unfenced(body) {
        let trimmed = line.trim_start();
        // Quote and bullet markers, a numbered-list marker (`1.`, `2)`), then bold or italics.
        let line = trimmed.trim_start_matches(['>', '-', '*', '+', ' ', '\t']);
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let line = match line[digits..].chars().next() {
            Some('.' | ')') if digits > 0 => &line[digits + 1..],
            _ => line,
        };
        let line = line.trim_start_matches([' ', '\t', '*', '_']);
        let lower = line.to_ascii_lowercase();
        let Some(rest) = ["depends on", "blocked by"]
            .iter()
            .find_map(|lead| lower.strip_prefix(lead))
            // A whole phrase, not the start of a longer word (`depends onboarding`).
            .filter(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
        else {
            continue;
        };
        let mut parts = rest.split('#');
        let mut before = parts.next().unwrap_or("");
        for part in parts {
            // `owner/repo#12` names another repository's issue: the word right before the `#`
            // has a name on both sides of a `/`. `#12/#14` and `#12-#14` are local.
            let word = before
                .rsplit(|c: char| c.is_whitespace() || ",;:()[]".contains(c))
                .next()
                .unwrap_or("");
            let named = |side: &str| {
                !side.is_empty()
                    && side
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            };
            let other_repo = word
                .split_once('/')
                .is_some_and(|(owner, repo)| named(owner) && named(repo));
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            if let (Ok(n), false) = (digits.parse::<u64>(), other_repo) {
                if n != number {
                    found.insert(n);
                }
            }
            before = part;
        }
    }
    found.into_iter().collect()
}

/// The lines of `body` outside fenced code blocks. An unclosed fence hides nothing: its lines
/// count too, so a stray fence can't make an item start early.
fn unfenced(body: &str) -> Vec<&str> {
    let mut counted: Vec<&str> = Vec::new();
    // The open fence's character and length, and the lines inside it so far.
    let mut fence: Option<(char, usize)> = None;
    let mut inside: Vec<&str> = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().filter(|c| *c == '`' || *c == '~');
        let run = marker.map_or(0, |m| trimmed.chars().take_while(|c| *c == m).count());
        match (fence, marker) {
            // A backtick fence's info string can't hold a backtick (CommonMark), so such a line
            // is text. The opening line is held with the fence's lines, so it counts too if the
            // fence never closes.
            (None, Some(m)) if run >= 3 && !(m == '`' && trimmed[run..].contains('`')) => {
                fence = Some((m, run));
                // Its info string, which is what would count.
                inside.push(&trimmed[run..]);
            }
            // Closed only by the same character, at least as many times, and nothing else.
            (Some((open, len)), Some(m))
                if m == open && run >= len && trimmed[run..].trim().is_empty() =>
            {
                fence = None;
                inside.clear();
            }
            (Some(_), _) => inside.push(line),
            (None, _) => counted.push(line),
        }
    }
    counted.extend(inside);
    counted
}

/// Whether issue or pull request `number` is open (a merged pull request is closed). One that
/// can't be read (a typo, a deleted issue) counts as open, so the item waits and `paja work
/// list` shows why.
pub(super) fn issue_is_open(forge: &dyn Forge, number: u64) -> Result<bool> {
    Ok(forge.state(number)? != IssueState::Closed)
}

/// Queued items that wait on open dependencies, as `#179 waits on #178`, for a run that found
/// nothing ready. None when no queued item is waiting.
pub fn waiting(home: &Home, repo: &str) -> Result<Option<String>> {
    let items = list(home, repo)?;
    let mut waiting: Vec<String> = items
        .iter()
        .filter(|item| is_waiting(item))
        .map(|item| {
            let on: Vec<String> = item.waiting_on.iter().map(|n| format!("#{n}")).collect();
            format!("#{} waits on {}", item.number, on.join(", "))
        })
        .collect();
    waiting.extend(cycle_note(&items));
    Ok((!waiting.is_empty()).then(|| waiting.join("; ")))
}

/// An open, queued item held back by open dependencies.
fn is_waiting(item: &WorkItem) -> bool {
    item.open && item.status == Status::Queued && !item.waiting_on.is_empty()
}

/// The "nothing can start" line for a dependency cycle among the waiting ones of `items` (as
/// `list` returns them), for `paja work list` and for a run that found nothing ready.
pub fn cycle_note(items: &[WorkItem]) -> Option<String> {
    let waiting: Vec<&WorkItem> = items.iter().filter(|item| is_waiting(item)).collect();
    cycle(&waiting).map(|cycle| {
        let shown: Vec<String> = cycle.iter().map(|n| format!("#{n}")).collect();
        format!(
            "{} wait on each other, so none can start; remove one `Depends on` line",
            shown.join(" -> ")
        )
    })
}

/// A dependency cycle among waiting items, as the numbers along it with the first repeated at
/// the end (`[3, 5, 3]`), or None.
fn cycle(items: &[&WorkItem]) -> Option<Vec<u64>> {
    cycle_search(items, usize::MAX).0
}

/// `cycle`, with how many times the search entered an item. It gives up, finding nothing, once
/// it has entered more than `limit`, so a test that bounds the work fails rather than hangs.
fn cycle_search(items: &[&WorkItem], limit: usize) -> (Option<Vec<u64>>, usize) {
    let mut entered = 0;
    let edges: BTreeMap<u64, &[u64]> = items
        .iter()
        .map(|item| (item.number, item.waiting_on.as_slice()))
        .collect();
    for &start in edges.keys() {
        // Depth first from `start`, keeping the path.
        let mut path = vec![start];
        // Each item is entered once per start, so the search stays linear in the edges.
        let mut seen = BTreeSet::from([start]);
        let mut stack = vec![(start, 0usize)];
        while let Some((node, next)) = stack.pop() {
            let deps = edges.get(&node).copied().unwrap_or_default();
            if let Some(&dep) = deps.get(next) {
                stack.push((node, next + 1));
                if dep == start {
                    path.push(start);
                    return (Some(path), entered);
                }
                if edges.contains_key(&dep) && seen.insert(dep) {
                    entered += 1;
                    if entered > limit {
                        return (None, entered);
                    }
                    path.push(dep);
                    stack.push((dep, 0));
                }
            } else {
                path.pop();
            }
        }
    }
    (None, entered)
}

#[cfg(test)]
mod tests {
    use super::{cycle_search, WorkItem};

    #[test]
    fn the_cycle_search_stays_fast_on_a_dense_graph() {
        // Every item waits on every later one: no cycle, and many paths.
        let items: Vec<WorkItem> = (1..=60u64)
            .map(|n| {
                serde_json::from_value(serde_json::json!({
                    "number": n, "title": "", "body": "", "url": "",
                    "open": true, "status": "queued",
                    "waiting_on": (n + 1..=60).collect::<Vec<u64>>()
                }))
                .unwrap()
            })
            .collect();
        let items: Vec<&WorkItem> = items.iter().collect();
        // Each start enters every other item at most once; a search that followed every path
        // would enter them exponentially many times, and stops at the limit.
        let (found, entered) = cycle_search(&items, 60 * 60);
        assert!(entered <= 60 * 60, "{entered}");
        assert!(found.is_none());
    }
}
