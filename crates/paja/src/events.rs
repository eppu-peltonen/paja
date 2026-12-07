//! The append-only event log: one JSON object per line, the core's single source of truth.
//!
//! Nothing is ever rewritten; the one exception is a write cut off mid-event, see `repair_tail`.
//! Current state (which environments exist, and later the queue and the inbox) is derived by
//! replaying the log.

pub mod compat;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The home lock, held while writing; released when this is dropped or the process exits.
/// [`EventLog::append`] takes one, and only `Home::lock` makes one (through this type's
/// crate-private `take`, which `.paja/structure` lets only `home.rs` call), so the compiler
/// keeps every write under the home's own lock. Outside the core, a lock can't be built:
///
/// ```compile_fail
/// fn forge(file: std::fs::File) -> paja::events::HomeLock {
///     paja::events::HomeLock { _file: file }
/// }
/// ```
///
/// nor taken on a file of the caller's choosing:
///
/// ```compile_fail
/// use paja::events::HomeLock as Lock;
/// let lock = Lock::take(std::path::Path::new("lock"), std::time::Duration::ZERO);
/// ```
#[derive(Debug)]
pub struct HomeLock {
    _file: File,
}

impl HomeLock {
    /// Take the OS file lock at `path` (the home's `lock`), waiting up to `limit` for another
    /// `paja` process to release it. The operating system releases it if the process dies,
    /// even on Ctrl-C or a crash. Only the home calls this, with its own lock file.
    pub(crate) fn take(path: &Path, limit: Duration) -> Result<HomeLock> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(HomeLock { _file: file }),
                Err(TryLockError::WouldBlock) => {
                    if started.elapsed() > limit {
                        bail!(
                            "timed out after {}s waiting for another paja process to release {}",
                            limit.as_secs(),
                            path.display()
                        );
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(TryLockError::Error(err)) => {
                    return Err(err).with_context(|| format!("locking {}", path.display()))
                }
            }
        }
    }
}

/// Unlocks explicitly before the file closes, as the home's run locks do: closing releases a
/// lock only once every copy of the handle is closed, and a child another thread is starting
/// holds a copy until it runs its program.
impl Drop for HomeLock {
    fn drop(&mut self) {
        let _ = self._file.unlock();
    }
}

/// Version of the event envelope. Bump only with a migration plan: old logs must stay readable.
pub const EVENT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Envelope version.
    pub v: u32,
    /// Position in the log, starting at 1 and never reused.
    pub seq: u64,
    /// Milliseconds since the Unix epoch when the event was written.
    pub ts_ms: u64,
    /// What happened, as `area.verb`, for example `env.created`.
    pub kind: String,
    /// Event-specific payload.
    pub data: Value,
}

#[derive(Debug, Clone)]
pub struct EventLog {
    path: PathBuf,
}

impl EventLog {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Read every event in order. A missing log is an empty log.
    ///
    /// Bytes after the last newline that are not a whole event are a write that was cut off
    /// (crash, full disk). It was never acknowledged, so it is skipped rather than treated as
    /// corruption. Any bad line that ends in a newline is an error naming its line.
    ///
    /// Events an older release wrote under names since renamed are read under today's names
    /// ([`compat::upgrade`]), and events about a repository its forge renamed under the
    /// repository's newest name ([`repos::read_renamed`]), so every replay sees one spelling.
    /// The lines themselves are never changed; [`EventLog::tail`] shows them as written.
    pub fn read_all(&self) -> Result<Vec<Event>> {
        let mut events = self.read_as_written()?;
        events.iter_mut().for_each(compat::upgrade);
        repos::read_renamed(&mut events);
        Ok(events)
    }

    /// Every event in order, exactly as written.
    fn read_as_written(&self) -> Result<Vec<Event>> {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(Vec::new());
        };
        let (complete, tail) = split_tail(&bytes);
        let mut events = Vec::new();
        for (index, line) in complete.split(|&b| b == b'\n').enumerate() {
            let at = || format!("{} line {}", self.path.display(), index + 1);
            let line = std::str::from_utf8(line)
                .with_context(|| format!("{} is not valid UTF-8", at()))?;
            if line.trim().is_empty() {
                continue;
            }
            let event: Event = serde_json::from_str(line)
                .with_context(|| format!("{} is not a valid event", at()))?;
            events.push(event);
        }
        if let Tail::Event(event) = classify_tail(tail) {
            events.push(event);
        }
        Ok(events)
    }

    /// The log's size in bytes, 0 when it is missing or can't be read. It only grows, so a wait
    /// can read the log again only once this changed.
    pub fn size(&self) -> u64 {
        fs::metadata(&self.path).map_or(0, |m| m.len())
    }

    /// The last `limit` events (all of them when `limit` is None), oldest first, as written.
    pub fn tail(&self, limit: Option<usize>) -> Result<Vec<Event>> {
        let mut events = self.read_as_written()?;
        if let Some(limit) = limit {
            let skip = events.len().saturating_sub(limit);
            events.drain(..skip);
        }
        Ok(events)
    }

    /// Append one event. Requires the home lock so sequence numbers stay unique.
    pub fn append(&self, _lock: &HomeLock, kind: &str, data: Value) -> Result<Event> {
        self.repair_tail()?;
        let seq = self.read_all()?.last().map_or(1, |last| last.seq + 1);
        let event = Event {
            v: EVENT_VERSION,
            seq,
            ts_ms: now_ms(),
            kind: kind.to_string(),
            data,
        };
        let mut line = serde_json::to_string(&event)?;
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .with_context(|| format!("opening {}", self.path.display()))?;
        file.write_all(line.as_bytes())
            .with_context(|| format!("writing {}", self.path.display()))?;
        file.sync_data()
            .with_context(|| format!("syncing {}", self.path.display()))?;
        Ok(event)
    }

    fn read_bytes(&self) -> Result<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("reading {}", self.path.display())),
        }
    }

    /// Before appending, make sure the log ends on a line boundary: finish a whole event that
    /// lost its newline, or cut off an unfinished write and keep its bytes in
    /// `events.jsonl.torn`. Only that unacknowledged tail is ever touched; a newline-terminated
    /// line is never changed or dropped.
    fn repair_tail(&self) -> Result<()> {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(());
        };
        let (complete, tail) = split_tail(&bytes);
        let repair = match classify_tail(tail) {
            Tail::None => return Ok(()),
            Tail::Event(_) => Repair::AddNewline,
            Tail::Torn => {
                // Keep the dropped bytes beside the log so nothing vanishes unseen.
                let aside = self.path.with_extension("jsonl.torn");
                let mut kept = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&aside)
                    .with_context(|| format!("opening {}", aside.display()))?;
                kept.write_all(tail)
                    .and_then(|()| kept.write_all(b"\n"))
                    .and_then(|()| kept.sync_data())
                    .with_context(|| format!("saving a torn write to {}", aside.display()))?;
                Repair::Truncate(complete.len() as u64)
            }
        };
        let mut file = OpenOptions::new()
            .write(true)
            .open(&self.path)
            .with_context(|| format!("opening {}", self.path.display()))?;
        let ctx = || format!("repairing the last line of {}", self.path.display());
        match repair {
            Repair::AddNewline => {
                file.seek(SeekFrom::End(0)).with_context(ctx)?;
                file.write_all(b"\n").with_context(ctx)?;
            }
            Repair::Truncate(len) => file.set_len(len).with_context(ctx)?,
        }
        file.sync_data().with_context(ctx)?;
        Ok(())
    }
}

enum Repair {
    AddNewline,
    Truncate(u64),
}

/// What the bytes after the last newline are.
///
/// `append` writes each event and its newline in one call and reports success only after
/// that, so bytes after the last newline were never acknowledged: they are either a whole
/// event that only lost its newline, or a write that stopped part-way (or junk such as the
/// NUL padding a power cut can leave).
enum Tail {
    /// The log ends on a newline.
    None,
    /// A whole event that only lost its newline.
    Event(Event),
    /// Anything else: an unacknowledged, unfinished write.
    Torn,
}

fn classify_tail(tail: &[u8]) -> Tail {
    if tail.is_empty() {
        return Tail::None;
    }
    match std::str::from_utf8(tail)
        .ok()
        .and_then(|text| serde_json::from_str::<Event>(text).ok())
    {
        Some(event) => Tail::Event(event),
        None => Tail::Torn,
    }
}

/// Split the log into its newline-terminated part and the bytes after the last newline.
fn split_tail(bytes: &[u8]) -> (&[u8], &[u8]) {
    let cut = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    bytes.split_at(cut)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub mod repos {
    //! The `repo.*` events: a repository its forge renamed or moved to another owner
    //! ([`Renamed`]), and one the person took off Paja's lists ([`Removed`]). They live under the log
    //! because a rename is applied where the log is read: [`read_renamed`] reads every event that
    //! names a renamed repository under its newest name, so each part's replay sees one name. The
    //! lines in `events.jsonl` are never changed.

    use std::collections::BTreeMap;

    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    use super::Event;

    /// [`Renamed`].
    pub const EV_RENAMED: &str = "repo.renamed";
    /// [`Removed`].
    pub const EV_REMOVED: &str = "repo.removed";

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

    /// Each renamed repository's newest name, by every name it had before, in lower case (GitHub's
    /// names are ASCII and match in any case). Renames chain: `a` to `b`, then `b` to `c`, reads `a`
    /// as `c`; a rename back to an earlier name makes that name the newest again.
    #[derive(Debug, Default)]
    pub struct Names(BTreeMap<String, String>);

    impl Names {
        /// The names the renames in `events` leave, in log order.
        pub fn of(events: &[Event]) -> Names {
            let mut names: BTreeMap<String, String> = BTreeMap::new();
            for renamed in events.iter().filter_map(Renamed::read) {
                for newest in names.values_mut() {
                    if renamed.from.eq_ignore_ascii_case(newest) {
                        newest.clone_from(&renamed.to);
                    }
                }
                names.insert(renamed.from.to_ascii_lowercase(), renamed.to.clone());
                // The new name is a name of its own now, even when it was an old one before.
                names.remove(&renamed.to.to_ascii_lowercase());
            }
            Names(names)
        }

        /// `repo`'s newest name: itself unless it was renamed.
        pub fn newest<'a>(&'a self, repo: &'a str) -> &'a str {
            self.0
                .get(&repo.to_ascii_lowercase())
                .map_or(repo, String::as_str)
        }

        pub fn is_empty(&self) -> bool {
            self.0.is_empty()
        }
    }

    /// Read each event's `repo` that names a renamed repository as its newest name ([`Names`]). The
    /// `repo.*` events themselves are read as written: a removal names the repository as it was
    /// called then.
    pub(super) fn read_renamed(events: &mut [Event]) {
        let names = Names::of(events);
        if names.is_empty() {
            return;
        }
        for event in events.iter_mut().filter(|e| !e.kind.starts_with("repo.")) {
            if let Some(Value::String(repo)) = event.data.get_mut("repo") {
                let newest = names.newest(repo);
                if newest != repo {
                    *repo = newest.to_string();
                }
            }
        }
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
        fn a_renamed_repository_reads_as_its_newest_name_before_and_after_the_rename() {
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
                renamed(4, "acme/old", "acme/new"),
                event(5, "work.claim", json!({ "repo": "acme/old", "number": 1 })),
                event(6, EV_REMOVED, json!({ "repo": "acme/old" })),
                event(7, "run.tampered", json!({ "repo": "/home/x/.git" })),
            ];
            assert_eq!(
                read(events),
                [
                    json!("acme/new"),
                    json!("acme/new"),
                    json!("acme/other"),
                    Value::Null,
                    json!("acme/new"),
                    json!("acme/old"),
                    json!("/home/x/.git"),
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
            let names = Names::of(&chain);
            assert_eq!(names.newest("a/one"), "b/three");
            assert_eq!(names.newest("a/two"), "b/three");
            assert_eq!(names.newest("b/three"), "b/three");
            assert_eq!(
                read(chain)[..3],
                [json!("b/three"), Value::Null, json!("b/three")]
            );

            let back = vec![renamed(1, "a/one", "a/two"), renamed(2, "a/two", "a/one")];
            let names = Names::of(&back);
            assert_eq!(names.newest("a/one"), "a/one");
            assert_eq!(names.newest("a/two"), "a/one");
        }

        #[test]
        fn a_rename_that_cannot_be_read_renames_nothing() {
            let events = vec![
                event(1, "work.imported", json!({ "repo": "a/one" })),
                event(2, EV_RENAMED, json!({ "from": "a/one" })),
                event(3, EV_RENAMED, json!({ "from": "", "to": "a/two" })),
                event(4, EV_RENAMED, json!({ "from": "a/one", "to": "" })),
            ];
            assert!(Names::of(&events).is_empty());
            assert_eq!(read(events)[0], json!("a/one"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Home;
    use serde_json::json;

    #[test]
    fn appends_in_order_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path()).unwrap();
        let log = home.events();
        assert!(log.read_all().unwrap().is_empty());

        let lock = home.lock().unwrap();
        let first = log.append(&lock, "test.one", json!({"a": 1})).unwrap();
        let second = log.append(&lock, "test.two", json!({})).unwrap();
        drop(lock);

        assert_eq!((first.seq, second.seq), (1, 2));
        let all = log.read_all().unwrap();
        assert_eq!(all, vec![first, second]);
    }

    #[test]
    fn rejects_a_corrupt_line_with_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        std::fs::write(&path, "not json\n").unwrap();
        let err = EventLog::new(path).read_all().unwrap_err();
        assert!(format!("{err:#}").contains("line 1"));
    }

    #[test]
    fn a_torn_last_write_is_skipped_and_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path()).unwrap();
        let log = home.events();
        let lock = home.lock().unwrap();
        log.append(&lock, "test.one", json!({})).unwrap();
        let path = dir.path().join("events.jsonl");
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"v\":1,\"seq\":2,\"ts_");
        std::fs::write(&path, &text).unwrap();

        assert_eq!(log.read_all().unwrap().len(), 1);
        let next = log.append(&lock, "test.two", json!({})).unwrap();
        assert_eq!(next.seq, 2);
        assert_eq!(log.read_all().unwrap().len(), 2);
    }

    #[test]
    fn junk_after_the_last_newline_is_set_aside_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path()).unwrap();
        let log = home.events();
        let lock = home.lock().unwrap();
        log.append(&lock, "test.one", json!({"ratio": 1.5}))
            .unwrap();
        let path = dir.path().join("events.jsonl");
        let good = std::fs::read(&path).unwrap();
        // NUL padding from a power cut, and a number cut after its '.'.
        for junk in [
            &b"\0\0\0\0"[..],
            b"{\"v\":1,\"seq\":2,\"data\":{\"r\":1.",
            b"{}\xc3",
        ] {
            let mut bytes = good.clone();
            bytes.extend_from_slice(junk);
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(log.read_all().unwrap().len(), 1);
            log.repair_tail().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), good, "after {junk:?}");
        }
        let aside = std::fs::read(dir.path().join("events.jsonl.torn")).unwrap();
        assert!(aside.starts_with(b"\0\0\0\0\n"));
    }

    #[test]
    fn a_bad_line_names_its_line_even_for_bad_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        std::fs::write(&path, b"\n\xff\n").unwrap();
        let err = EventLog::new(path).read_all().unwrap_err();
        assert!(format!("{err:#}").contains("line 2"), "{err:#}");
    }

    #[test]
    fn a_write_cut_inside_a_character_is_torn() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path()).unwrap();
        let log = home.events();
        let lock = home.lock().unwrap();
        log.append(&lock, "test.one", json!({})).unwrap();
        let path = dir.path().join("events.jsonl");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(b"{\"v\":1,\"seq\":2,\"kind\":\"\xc3");
        std::fs::write(&path, &bytes).unwrap();

        assert_eq!(log.read_all().unwrap().len(), 1);
        assert_eq!(log.append(&lock, "test.two", json!({})).unwrap().seq, 2);
        assert_eq!(log.read_all().unwrap().len(), 2);
    }
}
