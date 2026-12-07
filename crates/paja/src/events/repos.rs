//! The `repo.*` events: a repository its forge renamed or moved to another owner
//! ([`Renamed`]), and one the person took off Paja's lists ([`Removed`]). They live under the log
//! because a rename is applied where the log is read: [`read_renamed`] reads each event written
//! before a rename that names the renamed repository under its newest name, so each part's
//! replay sees one name. The lines in `events.jsonl` are never changed.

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

/// Read each event written before a rename that names the renamed repository (any letter case:
/// GitHub's names are ASCII and match in any case) under the repository's newest name. The log
/// is walked newest first, so a rename reaches only what came before it: renames chain (`a` to
/// `b`, then `b` to `c`, reads `a` as `c`), a rename back makes the old name newest again, and a
/// name used again after a rename (by a new repository, or one swapped in) stays that
/// repository's own. The `repo.*` events themselves are read as written.
pub(super) fn read_renamed(events: &mut [Event]) {
    if !events.iter().any(|e| e.kind == EV_RENAMED) {
        return;
    }
    // Each name an earlier event may use, in lower case, with what it reads as.
    let mut newest: BTreeMap<String, String> = BTreeMap::new();
    for event in events.iter_mut().rev() {
        if let Some(renamed) = Renamed::read(event) {
            let to = newest
                .get(&renamed.to.to_ascii_lowercase())
                .cloned()
                .unwrap_or(renamed.to);
            newest.insert(renamed.from.to_ascii_lowercase(), to);
            continue;
        }
        if event.kind.starts_with("repo.") {
            continue;
        }
        for key in NAMING {
            if let Some(Value::String(repo)) = event.data.get_mut(*key) {
                if let Some(name) = newest.get(&repo.to_ascii_lowercase()) {
                    repo.clone_from(name);
                }
            }
        }
    }
}

/// Every name the renames in `events` carried over to `repo`, as written: what an environment
/// made before a rename is named after.
pub fn former(events: &[Event], repo: &str) -> BTreeSet<String> {
    let renames: Vec<Renamed> = events.iter().filter_map(Renamed::read).collect();
    let mut names = BTreeSet::new();
    let mut reached = vec![repo.to_ascii_lowercase()];
    while let Some(name) = reached.pop() {
        for renamed in renames.iter().filter(|r| r.to.eq_ignore_ascii_case(&name)) {
            if !renamed.from.eq_ignore_ascii_case(repo) && names.insert(renamed.from.clone()) {
                reached.push(renamed.from.to_ascii_lowercase());
            }
        }
    }
    names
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
        ];
        assert_eq!(
            read(reused),
            [json!("acme/new"), Value::Null, json!("acme/old")]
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
