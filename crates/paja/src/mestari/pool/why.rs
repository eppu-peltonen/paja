//! Why a queued item isn't on a worker, as `paja factory status` and Paja Desk say it.

use super::NO_POOL;
use crate::jono;

/// Bytes in a gigabyte, as the disk's sizes are said.
const GB: f64 = (1u64 << 30) as f64;

/// Why a queued item isn't in a worker, which [`WaitingItem::why`] says in words.
pub(super) enum Why {
    /// It waits on other issues, as [`jono::waits_on`] says.
    WaitsOn(String),
    NoPool,
    /// Another factory holds it on GitHub, under this factory id.
    HeldBy(String),
    /// Its files overlap this worker's item's, for this reason.
    Overlaps(u64, String),
    Planning,
    /// Its last worker ended on this error (none in logs of older releases); it waits for the next
    /// timed sync or a new pool run.
    WorkerErrored(Option<String>),
    /// The sandbox's disk has no room for another build: its free space and the room one
    /// needs, in bytes.
    DiskSpace {
        free: u64,
        needed: u64,
    },
    /// Nothing but a busy pool: it is ready.
    NoFreeWorker,
    /// The pool starts nothing until a usage window resets at this time.
    Paused(u64),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::WaitsOn(text) => f.write_str(text),
            Why::HeldBy(factory) if factory == jono::WAITING_HOLDER => {
                write!(
                    f,
                    "set waiting from another machine (its issue has the waiting label)"
                )
            }
            Why::HeldBy(factory) => write!(f, "claimed by factory {factory} on GitHub"),
            Why::NoPool => f.write_str(NO_POOL),
            Why::Overlaps(other, why) => write!(f, "overlaps #{other}: {why}"),
            Why::Planning => f.write_str("planning which files it touches"),
            Why::WorkerErrored(error) => {
                match error {
                    Some(error) => {
                        write!(f, "its last run failed: {}. ", error.trim_end_matches('.'))?
                    }
                    None => f.write_str(
                        "its last run failed (the factory's output says why: Paja Desk keeps it \
                         in the `desk` folder of Paja's home). ",
                    )?,
                }
                f.write_str(
                    "Fix that (`paja run --check` checks the setup), then stop and start the \
                     factory to try it again now; otherwise it is tried again at the next timed \
                     sync",
                )
            }
            Why::DiskSpace { free, needed } => write!(
                f,
                "waits for disk space: the sandbox has {:.1} GB free and another build needs \
                 {:.1} GB (see \"The sandbox's disk is full\" in docs/troubleshooting.md)",
                *free as f64 / GB,
                *needed as f64 / GB
            ),
            Why::NoFreeWorker => f.write_str("no free worker"),
            Why::Paused(until) => write!(
                f,
                "paused until a usage window resets at {}",
                crate::mestari::format_utc(*until)
            ),
        }
    }
}
