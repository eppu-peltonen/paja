//! The sandbox's disk in the run's rules: when a failed check is the disk's fault and not the
//! change's, what Vasara does then, and how much room one more item's build needs. Takes what
//! the disk said and returns what to do; the prune, the wait and the reading of the disk happen
//! at the edge (`world.rs`).

use std::time::Duration;

use super::steps::{Ask, Then};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// The free space one more item's build needs in the sandbox: a build directory of a few
/// gigabytes, its test files and room to spare. The pool admits another item only when the disk
/// has this much, and a run waiting for space goes on once it has.
pub(in crate::mestari) const BUILD_ROOM: u64 = 4 * GIB;

/// How long after a worker starts its build may still be growing toward its size: until then the
/// pool counts [`BUILD_ROOM`] as taken for it, since a reading of the disk doesn't show it yet.
pub(in crate::mestari) const BUILD_WARM_UP: Duration = Duration::from_secs(15 * 60);

/// Under this much free space a failed check counts as failed for the disk, whatever it printed.
pub(in crate::mestari) const FULL_FLOOR: u64 = 512 * MIB;

/// How long a run waits for space when pruning didn't make enough, before it parks the item.
pub(in crate::mestari) const WAIT_LIMIT: Duration = Duration::from_secs(30 * 60);

/// How often a run waiting for space looks at the disk again.
pub(in crate::mestari) const WAIT_EVERY: Duration = Duration::from_secs(60);

/// What the output of a check that ran out of space says, as the C library, Node and Python
/// word it.
const FULL_SAID: &[&str] = &["No space left on device", "ENOSPC", "Disk quota exceeded"];

/// Whether a check's `failure` (what it printed) or the disk's `free` space says the check failed
/// because the disk is full, not because of the change.
pub(in crate::mestari) fn is_full(failure: &str, free: Option<u64>) -> bool {
    FULL_SAID.iter().any(|said| failure.contains(said)) || free.is_some_and(|f| f < FULL_FLOOR)
}

/// Whether a check's `failure` is still the full disk's after `tried`. At first, what it printed
/// or the free space says so ([`is_full`]). Once Vasara pruned or waited, only while the disk is
/// read and still has no room for a build: a failure that still says the disk is full on a disk
/// with room, or on one that can't be read, is the change's (a test that prints those words) and
/// goes to the builder.
pub(in crate::mestari) fn still_full(failure: &str, free: Option<u64>, tried: Tried) -> bool {
    match tried {
        Tried::Nothing => is_full(failure, free),
        Tried::Pruned | Tried::Waited(_) => is_full(failure, free) && !has_room(free),
    }
}

/// Whether a disk with `free` bytes free has room for a build. A disk that can't be read (the
/// host) counts as having room: it isn't Paja's to keep clear.
pub(in crate::mestari) fn has_room(free: Option<u64>) -> bool {
    free.is_none_or(|free| free >= BUILD_ROOM)
}

/// What a run has done about a full disk so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::mestari) enum Tried {
    /// Nothing yet: the checks just failed on a full disk.
    Nothing,
    /// Pruned what was safe to remove, then ran the checks again.
    Pruned,
    /// Waited this long for space, in all.
    Waited(Duration),
}

/// What a run does next about a full disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::mestari) enum Next {
    /// Prune what is safe to remove, then run the checks again on the same commit.
    Prune,
    /// Wait this long, then look at the disk again; run the checks again once it has room.
    Wait(Duration),
    /// Stop waiting: park the item and tell the person.
    Park,
}

/// What follows a check that failed on a full disk, after `tried`: a prune first, then waits of
/// [`WAIT_EVERY`] until [`WAIT_LIMIT`], then the item is parked. None of it is a round, and no
/// builder is called.
pub(in crate::mestari) fn next(tried: Tried) -> Next {
    match tried {
        Tried::Nothing => Next::Prune,
        Tried::Pruned => Next::Wait(WAIT_EVERY),
        Tried::Waited(waited) if waited >= WAIT_LIMIT => Next::Park,
        Tried::Waited(_) => Next::Wait(WAIT_EVERY),
    }
}

/// What `tried` becomes after `next`.
pub(in crate::mestari) fn after(tried: Tried, next: Next) -> Tried {
    match (tried, next) {
        (_, Next::Prune) => Tried::Pruned,
        (Tried::Waited(waited), Next::Wait(more)) => Tried::Waited(waited + more),
        (_, Next::Wait(more)) => Tried::Waited(more),
        (tried, Next::Park) => tried,
    }
}

/// The question the parked item asks the person: the sandbox's disk stayed full, with its
/// largest directories (`largest`, each a path and its size in bytes).
pub(super) fn parked(largest: &[(String, u64)]) -> Then {
    let mut named = largest
        .iter()
        .map(|(path, size)| format!("{path} ({:.1} GB)", *size as f64 / GIB as f64))
        .collect::<Vec<_>>()
        .join(", ");
    if named.is_empty() {
        named = "(the sandbox couldn't say)".to_string();
    }
    let minutes = WAIT_LIMIT.as_secs() / 60;
    Then::Ask(Ask {
        question: format!(
            "The sandbox's disk is full, so Vasara's checks can't run. Paja removed what was safe \
             to remove and waited {minutes} minutes for space. The largest directories: {named}. \
             Free space in the sandbox (see \"The sandbox's disk is full\" in \
             docs/troubleshooting.md), then answer, and the run goes on."
        ),
        happened: format!(
            "Vasara's checks failed because the sandbox's disk was full, not because of the \
             change. Pruning and {minutes} minutes of waiting left too little space. No round \
             was used and the builder wasn't called."
        ),
        option: Some("Space is freed in the sandbox: go on with the run.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_is_told_by_the_output_or_the_free_space() {
        assert!(is_full(
            "error: No space left on device (os error 28)",
            None
        ));
        assert!(is_full("npm ERR! code ENOSPC", Some(10 * GIB)));
        assert!(is_full("test failed", Some(FULL_FLOOR - 1)));
        assert!(!is_full("test failed", Some(FULL_FLOOR)));
        assert!(!is_full("test failed", None));
    }

    #[test]
    fn after_a_prune_a_failure_that_says_full_on_a_disk_with_room_is_the_change_s() {
        let said = "error: No space left on device (os error 28)";
        // At first the words are enough, whatever the disk.
        assert!(still_full(said, Some(2 * BUILD_ROOM), Tried::Nothing));
        assert!(still_full(said, None, Tried::Nothing));
        // After a prune or a wait, only a disk read without room for a build is still full.
        for tried in [Tried::Pruned, Tried::Waited(WAIT_EVERY)] {
            assert!(!still_full(said, Some(2 * BUILD_ROOM), tried));
            assert!(!still_full(said, None, tried));
            assert!(still_full(said, Some(BUILD_ROOM - 1), tried));
            assert!(still_full("test failed", Some(FULL_FLOOR - 1), tried));
            assert!(!still_full("test failed", Some(BUILD_ROOM - 1), tried));
        }
    }

    #[test]
    fn room_is_one_build_and_an_unknown_disk_has_it() {
        assert!(has_room(None));
        assert!(has_room(Some(BUILD_ROOM)));
        assert!(!has_room(Some(BUILD_ROOM - 1)));
    }

    #[test]
    fn a_full_disk_is_pruned_then_waited_on_then_parked() {
        let mut tried = Tried::Nothing;
        let mut steps = Vec::new();
        loop {
            let step = next(tried);
            steps.push(step);
            if step == Next::Park {
                break;
            }
            tried = after(tried, step);
        }
        let waits = (WAIT_LIMIT.as_secs() / WAIT_EVERY.as_secs()) as usize;
        assert_eq!(steps[0], Next::Prune);
        assert_eq!(steps.len(), 1 + waits + 1);
        assert!(steps[1..=waits]
            .iter()
            .all(|s| *s == Next::Wait(WAIT_EVERY)));
    }

    #[test]
    fn the_parked_question_names_the_largest_directories() {
        let Then::Ask(ask) = parked(&[("/h/.cache/paja-target/w-1".into(), 3 * GIB)]) else {
            panic!("not a question");
        };
        assert!(
            ask.question.contains("/h/.cache/paja-target/w-1 (3.0 GB)"),
            "{}",
            ask.question
        );
        assert!(ask.happened.contains("No round"), "{}", ask.happened);
    }
}
