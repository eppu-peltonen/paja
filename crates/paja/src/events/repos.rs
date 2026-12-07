//! The `repo.*` events: a repository its forge renamed or moved to another owner
//! ([`Renamed`]), and one the person took off Paja's lists ([`Removed`]). They live under the log
//! because a rename is applied where the log is read: [`read_renamed`] reads each event that
//! names a renamed repository under its newest name, so each part's replay sees one name. The lines in `events.jsonl` are never changed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Event;

/// [`Renamed`].
pub const EV_RENAMED: &str = "repo.renamed";
/// [`Removed`].
pub const EV_REMOVED: &str = "repo.removed";

/// The payload keys that name a repository as `owner/name`: an item's or a run's `repo`, and a
/// tamper stop's `work_repo` (its `repo` is a git directory, which no rename names).
const NAMING: &[&str] = &["repo", "work_repo"];

/// [`EV_RENAMED`]: the repository `from` (`owner/name`) is called `to` now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

/// [`EV_REMOVED`]: the person took repository `repo` (`owner/name`) off Paja's lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub repo: String,
}

impl Renamed {
    /// `event` as a rename: None for another kind, and for one whose payload can't be read or
    /// names no repository, which renames nothing.
    pub fn read(event: &Event) -> Option<Renamed> {
        let renamed: Renamed = (event.kind == EV_RENAMED)
            .then(|| Renamed::deserialize(&event.data).ok())
            .flatten()?;
        (!renamed.from.is_empty() && !renamed.to.is_empty()).then_some(renamed)
    }
}

impl Removed {
    /// `event` as a removal: None for another kind, and for one that can't be read.
    pub fn read(event: &Event) -> Option<Removed> {
        (event.kind == EV_REMOVED)
            .then(|| Removed::deserialize(&event.data).ok())
            .flatten()
    }
}

/// The kinds only a sync writes, and only for the repository `gh` names in its checkout: one of
/// them naming a name another repository was renamed away from shows that a repository is called
/// that again (a new one, or one swapped in).
const SYNCED: &[&str] = &["work.imported", "work.synced", "work.checkout"];

/// Which repository each name in the log means at each point, as [`Repos::of`] finds it.
struct Repos {
    /// Each repository's names, oldest first; the last is what it reads as.
    names: Vec<Vec<String>>,
    /// Each event's key of [`NAMING`] that names a repository, with that repository.
    named: Vec<(usize, &'static str, usize)>,
    /// The repository each name means once the whole log is read, by the name in lower case.
    means: BTreeMap<String, usize>,
}

impl Repos {
    /// Walk the log oldest first. A name first seen is a repository of its own. A rename gives
    /// the repository `from` means its new name, and `to` means it from then on (whatever `to`
    /// meant before is another repository). `from` keeps meaning it too, so what a run already
    /// going writes under the old name carries over, until a sync names `from` again
    /// ([`SYNCED`]): from then on it is another repository's.
    fn of(events: &[Event]) -> Repos {
        let mut repos = Repos {
            names: Vec::new(),
            named: Vec::new(),
            means: BTreeMap::new(),
        };
        let mut means: BTreeMap<String, usize> = BTreeMap::new();
        for (at, event) in events.iter().enumerate() {
            if let Some(renamed) = Renamed::read(event) {
                let from = renamed.from.to_ascii_lowercase();
                let id = match means.get(&from) {
                    Some(id) => *id,
                    None => repos.add(&renamed.from),
                };
                repos.names[id].push(renamed.to.clone());
                means.insert(from, id);
                means.insert(renamed.to.to_ascii_lowercase(), id);
                continue;
            }
            if event.kind.starts_with("repo.") {
                continue;
            }
            for key in NAMING {
                let Some(name) = event.data.get(*key).and_then(Value::as_str) else {
                    continue;
                };
                let lower = name.to_ascii_lowercase();
                let taken_again = |id: usize| {
                    SYNCED.contains(&event.kind.as_str())
                        && !repos.newest(id).eq_ignore_ascii_case(name)
                };
                let id = match means.get(&lower) {
                    Some(id) if !taken_again(*id) => *id,
                    _ => {
                        let id = repos.add(name);
                        means.insert(lower, id);
                        id
                    }
                };
                repos.named.push((at, key, id));
            }
        }
        repos.means = means;
        repos
    }

    /// The name repository `id` reads as: its newest if it was ever renamed, else None, and
    /// each of its events keeps the spelling it was written in.
    fn renamed(&self, id: usize) -> Option<&str> {
        (self.names[id].len() > 1).then(|| self.newest(id))
    }

    /// A repository first seen as `name`.
    fn add(&mut self, name: &str) -> usize {
        self.names.push(vec![name.to_string()]);
        self.names.len() - 1
    }

    fn newest(&self, id: usize) -> &str {
        self.names[id].last().map_or("", String::as_str)
    }
}

/// Read each event that names a repository (`repo`, or a tamper stop's `work_repo`) under the
/// repository's newest name, in any letter case (GitHub's names are ASCII and match in any
/// case), as [`Repos::of`] tells the repositories apart: renames chain (`a` to `b`, then `b` to
/// `c`, reads `a` as `c`), a rename back makes the old name newest again, what a run already
/// going writes under the old name carries over, and a name a sync uses again after a rename (a
/// new repository, or one swapped in) is that repository's own. The `repo.*` events themselves
/// are read as written.
pub(super) fn read_renamed(events: &mut [Event]) {
    if !events.iter().any(|e| e.kind == EV_RENAMED) {
        return;
    }
    let repos = Repos::of(events);
    for (at, key, id) in &repos.named {
        // A repository never renamed (or a path) keeps each spelling as written.
        let Some(newest) = repos.renamed(*id) else {
            continue;
        };
        if let Some(Value::String(repo)) = events[*at].data.get_mut(*key) {
            if repo != newest {
                *repo = newest.to_string();
            }
        }
    }
}

/// What the repository `repo` (`owner/name`, any letter case) means at the end of `events` is
/// called now: `repo` itself unless it was renamed. A run that started before a rename still
/// finds its item by the name it started with.
pub fn current(events: &[Event], repo: &str) -> String {
    if !events.iter().any(|e| e.kind == EV_RENAMED) {
        return repo.to_string();
    }
    let repos = Repos::of(events);
    repos
        .means
        .get(&repo.to_ascii_lowercase())
        .and_then(|id| repos.renamed(*id))
        .map_or_else(|| repo.to_string(), str::to_string)
}

/// Every earlier name of the repository called `repo` now, spelled as written: what an
/// environment made before a rename is named after.
pub fn former(events: &[Event], repo: &str) -> BTreeSet<String> {
    Repos::of(events)
        .names
        .iter()
        .filter(|names| names.last().is_some_and(|n| n.eq_ignore_ascii_case(repo)))
        .flat_map(|names| {
            let newest = names.last();
            names
                .iter()
                .filter(move |name| Some(*name) != newest)
                .cloned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn event(seq: u64, kind: &str, data: Value) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: kind.into(),
            data,
        }
    }

    fn renamed(seq: u64, from: &str, to: &str) -> Event {
        event(seq, EV_RENAMED, json!({ "from": from, "to": to }))
    }

    fn read(mut events: Vec<Event>) -> Vec<Value> {
        read_renamed(&mut events);
        events.into_iter().map(|e| e.data["repo"].clone()).collect()
    }

    #[test]
    fn a_renamed_repository_reads_as_its_newest_name_before_the_rename() {
        let events = vec![
            event(
                1,
                "work.imported",
                json!({ "repo": "acme/old", "number": 1 }),
            ),
            event(
                2,
                "settings.model",
                json!({ "repo": "Acme/Old", "role": "build" }),
            ),
            event(
                3,
                "work.status",
                json!({ "repo": "acme/other", "number": 1 }),
            ),
            event(
                4,
                "run.tampered",
                json!({ "repo": "/x/.git", "work_repo": "acme/old" }),
            ),
            renamed(5, "acme/old", "acme/new"),
            event(6, EV_REMOVED, json!({ "repo": "acme/old" })),
        ];
        let mut read_as = events.clone();
        read_renamed(&mut read_as);
        assert_eq!(read_as[3].data["work_repo"], "acme/new");
        assert_eq!(
            read(events),
            [
                json!("acme/new"),
                json!("acme/new"),
                json!("acme/other"),
                json!("/x/.git"),
                Value::Null,
                json!("acme/old"),
            ]
        );
    }

    #[test]
    fn renames_chain_and_a_rename_back_makes_the_old_name_newest_again() {
        let chain = vec![
            event(1, "work.imported", json!({ "repo": "a/one" })),
            renamed(2, "a/one", "a/two"),
            event(3, "work.imported", json!({ "repo": "a/two" })),
            renamed(4, "A/Two", "b/three"),
        ];
        assert_eq!(
            read(chain)[..3],
            [json!("b/three"), Value::Null, json!("b/three")]
        );
        let back = vec![
            event(1, "work.imported", json!({ "repo": "a/one" })),
            renamed(2, "a/one", "a/two"),
            event(3, "work.imported", json!({ "repo": "a/two" })),
            renamed(4, "a/two", "a/one"),
        ];
        assert_eq!(
            read(back)[..3],
            [json!("a/one"), Value::Null, json!("a/one")]
        );
        let events = [renamed(1, "a/one", "a/two"), renamed(2, "a/two", "b/three")];
        assert_eq!(
            former(&events, "B/Three"),
            BTreeSet::from(["a/one".into(), "a/two".into()])
        );
    }

    #[test]
    fn a_name_used_again_after_a_rename_is_another_repositorys() {
        // acme/app became acme/app-old; then acme/app-v2 was renamed to acme/app.
        let swap = vec![
            event(
                1,
                "work.imported",
                json!({ "repo": "acme/app", "number": 1 }),
            ),
            renamed(2, "acme/app", "acme/app-old"),
            event(
                3,
                "work.imported",
                json!({ "repo": "acme/app-v2", "number": 1 }),
            ),
            renamed(4, "acme/app-v2", "acme/app"),
            event(
                5,
                "work.imported",
                json!({ "repo": "acme/app", "number": 2 }),
            ),
        ];
        assert_eq!(
            read(swap),
            [
                json!("acme/app-old"),
                Value::Null,
                json!("acme/app"),
                Value::Null,
                json!("acme/app"),
            ]
        );
        let swap = [
            renamed(1, "acme/app", "acme/app-old"),
            renamed(2, "acme/app-v2", "acme/app"),
        ];
        let former_names = BTreeSet::from(["acme/app".to_string()]);
        assert_eq!(former(&swap, "acme/app-old"), former_names);
        // A new repository made under a name another one left behind.
        let reused = vec![
            event(
                1,
                "work.imported",
                json!({ "repo": "acme/old", "number": 1 }),
            ),
            renamed(2, "acme/old", "acme/new"),
            event(
                3,
                "work.imported",
                json!({ "repo": "acme/old", "number": 1 }),
            ),
            event(4, "work.status", json!({ "repo": "acme/old", "number": 1 })),
        ];
        let read_as = [
            json!("acme/new"),
            Value::Null,
            json!("acme/old"),
            json!("acme/old"),
        ];
        assert_eq!(read(reused), read_as);
        // A deleted repository's name, taken by a rename, stays the deleted one's before it.
        let taken = vec![
            event(1, "work.imported", json!({ "repo": "acme/b", "number": 1 })),
            renamed(2, "acme/a", "acme/b"),
            renamed(3, "acme/b", "acme/c"),
        ];
        assert_eq!(read(taken)[0], json!("acme/b"));
    }

    #[test]
    fn a_name_never_renamed_keeps_each_spelling_and_current_follows_renames() {
        let events = vec![
            event(1, "env.created", json!({ "repo": "/x/Work/App" })),
            event(2, "env.created", json!({ "repo": "/x/work/app" })),
            event(3, "work.imported", json!({ "repo": "acme/old" })),
            renamed(4, "x/y", "x/z"),
            renamed(5, "acme/old", "acme/new"),
        ];
        assert_eq!(current(&events, "Acme/Old"), "acme/new");
        assert_eq!(current(&events, "x/y"), "x/z");
        assert_eq!(current(&events, "acme/other"), "acme/other");
        assert_eq!(
            read(events)[..2],
            [json!("/x/Work/App"), json!("/x/work/app")]
        );
    }

    #[test]
    fn what_a_run_writes_under_the_old_name_after_the_rename_carries_over() {
        let events = vec![
            event(
                1,
                "work.imported",
                json!({ "repo": "acme/old", "number": 1 }),
            ),
            renamed(2, "acme/old", "acme/new"),
            event(3, "work.status", json!({ "repo": "acme/old", "number": 1 })),
            event(4, "run.round", json!({ "repo": "Acme/Old", "number": 1 })),
        ];
        let read_as = [
            json!("acme/new"),
            Value::Null,
            json!("acme/new"),
            json!("acme/new"),
        ];
        assert_eq!(read(events), read_as);
        // A change of letter case only.
        let case = vec![
            event(
                1,
                "work.imported",
                json!({ "repo": "Acme/App", "number": 1 }),
            ),
            renamed(2, "Acme/App", "acme/app"),
            event(
                3,
                "work.imported",
                json!({ "repo": "acme/app", "number": 2 }),
            ),
        ];
        assert_eq!(
            read(case),
            [json!("acme/app"), Value::Null, json!("acme/app")]
        );
    }

    #[test]
    fn a_rename_that_cannot_be_read_renames_nothing() {
        let events = vec![
            event(1, "work.imported", json!({ "repo": "a/one" })),
            event(2, EV_RENAMED, json!({ "from": "a/one" })),
            event(3, EV_RENAMED, json!({ "from": "", "to": "a/two" })),
            event(4, EV_RENAMED, json!({ "from": "a/one", "to": "" })),
        ];
        assert_eq!(read(events)[0], json!("a/one"));
    }
}
