//! Dependencies between issues: the `Depends on #N` lines Jono reads from an issue's body,
//! whether a dependency outside the queue is still open, and what the queued items that wait on
//! open ones are told.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{list, Issue, Status, WorkItem};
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

/// An open issue outside the queue (it has no work label) that a queued item depends on: a step
/// only the person can take, such as registering a CI runner or choosing a licence. It holds its
/// dependents until the person closes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonItem {
    pub number: u64,
    pub title: String,
    pub url: String,
}

/// The dependencies outside the queue a sync found still open, each with the issue the person
/// closes when it is one; None for a pull request, or an issue the forge couldn't show, which
/// the dependents wait on all the same.
pub type OpenOutside = BTreeMap<u64, Option<PersonItem>>;

/// Which of the dependencies `issues` name outside them are still open, asking the forge about
/// each once. One in `issues` is in the queue, so open by definition.
pub(super) fn open_outside(forge: &dyn Forge, issues: &[Issue]) -> Result<OpenOutside> {
    let queued: BTreeSet<u64> = issues.iter().map(|issue| issue.number).collect();
    let outside: BTreeSet<u64> = issues
        .iter()
        .flat_map(|issue| dependencies(issue.number, &issue.body))
        .filter(|n| !queued.contains(n))
        .collect();
    let mut open = OpenOutside::new();
    for number in outside {
        if issue_is_open(forge, number)? {
            open.insert(number, person_item(forge, number));
        }
    }
    Ok(open)
}

/// Issue `number` as the person's step, or None when the forge can't show it as an open issue
/// (a pull request, or one it couldn't read): the item waits on it without naming it to them.
fn person_item(forge: &dyn Forge, number: u64) -> Option<PersonItem> {
    let issue = forge.issue(number).ok()?;
    if issue.is_closed() || issue.pull_request {
        return None;
    }
    Some(PersonItem {
        number,
        title: issue.title,
        url: issue.url,
    })
}

/// An open person item that holds queued work, once per person item: what the person closes to
/// let `holds` start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonWait {
    /// The repository both the person item and the items it holds belong to.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// The queued items it holds, in queue order.
    pub holds: Vec<u64>,
}

impl PersonWait {
    /// One line for the person: `waits on you: close #16 "Register a runner" when it's done
    /// (<url>, holds #12, #14)`.
    pub fn describe(&self) -> String {
        let holds: Vec<String> = self.holds.iter().map(|n| format!("#{n}")).collect();
        format!(
            "waits on you: close #{} {:?} when it's done ({}, holds {})",
            self.number,
            self.title,
            self.url,
            holds.join(", ")
        )
    }
}

/// The open person items that hold the waiting ones of `items` (as `list` or `list_all` returns
/// them), once each, by repository and number.
pub fn waits_on_you(items: &[WorkItem]) -> Vec<PersonWait> {
    let mut waits: BTreeMap<(String, u64), PersonWait> = BTreeMap::new();
    for item in items.iter().filter(|item| is_waiting(item)) {
        for person in &item.waiting_on_person {
            let key = (item.repo.clone(), person.number);
            let wait = waits.entry(key).or_insert_with(|| PersonWait {
                repo: item.repo.clone(),
                number: person.number,
                title: person.title.clone(),
                url: person.url.clone(),
                holds: Vec::new(),
            });
            wait.holds.push(item.number);
        }
    }
    waits.into_values().collect()
}

/// What holds a waiting item back, for its card and a run that found nothing ready: `waits on
/// #12` for queued or unknown dependencies, `waits on you: close #16 when it's done` for person
/// items, or both, as `waits on #12, and on you: close #16 when it's done`.
pub fn waits_on(item: &WorkItem) -> String {
    let named = |numbers: Vec<u64>| -> String {
        let shown: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
        shown.join(", ")
    };
    let person: Vec<u64> = item.waiting_on_person.iter().map(|p| p.number).collect();
    let plain: Vec<u64> = item
        .waiting_on
        .iter()
        .copied()
        .filter(|n| !person.contains(n))
        .collect();
    let yours = match person.len() {
        1 => format!("close {} when it's done", named(person)),
        _ => format!("close {} when they're done", named(person)),
    };
    match (plain.is_empty(), item.waiting_on_person.is_empty()) {
        (false, true) => format!("waits on {}", named(plain)),
        (true, false) => format!("waits on you: {yours}"),
        (false, false) => format!("waits on {}, and on you: {yours}", named(plain)),
        (true, true) => String::new(),
    }
}

/// Queued items that wait on open dependencies, as `#179 waits on #178`, then each person item
/// that holds them ([`PersonWait::describe`]), for a run that found nothing ready. None when no
/// queued item is waiting.
pub fn waiting(home: &Home, repo: &str) -> Result<Option<String>> {
    let items = list(home, repo)?;
    let mut waiting: Vec<String> = items
        .iter()
        .filter(|item| is_waiting(item))
        .map(|item| format!("#{} {}", item.number, waits_on(item)))
        .collect();
    waiting.extend(waits_on_you(&items).iter().map(PersonWait::describe));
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
