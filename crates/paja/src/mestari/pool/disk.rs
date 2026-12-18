//! The pool's reading of the sandbox's disk: how many items it has room for, read cheaply and
//! not too often, and the `pool.disk` events that say when queued items wait for space.

use std::time::{Duration, Instant};

use anyhow::Result;

use super::{admit, ev, record, Pool, PoolEvent};
use crate::mestari::decide::disk::{has_room, BUILD_ROOM, BUILD_WARM_UP};
use crate::mestari::progress;

/// The longest the pool goes on a reading of the sandbox's free space before it reads it again.
const DISK_EVERY: Duration = Duration::from_secs(10);

impl Pool<'_> {
    /// How many of `free` workers the sandbox's disk lets start now ([`admit::disk_allows`]),
    /// with `queued` items waiting for one: all of them when nothing is queued, which reads no
    /// disk. Records `pool.disk` when the pool begins or stops holding items back for space.
    pub(super) fn disk_allows(&mut self, free: usize, queued: usize) -> Result<usize> {
        if free == 0 || queued == 0 {
            return Ok(free);
        }
        let running = self.workers.len();
        let space = self.free_space(running);
        let starting = (self.workers.values())
            .filter(|worker| worker.started.elapsed() < BUILD_WARM_UP)
            .count();
        let allowed = admit::disk_allows(free, space, running, starting);
        let waits = allowed < free.min(queued);
        if waits != self.disk_waits {
            self.disk_waits = waits;
            let event = ev::DiskSpace {
                repo: self.name.to_string(),
                waits,
                free: space.unwrap_or_default(),
                needed: BUILD_ROOM,
            };
            record(self.home, &PoolEvent::DiskSpace(event))?;
            if waits {
                progress(
                    "the sandbox's disk has no room for another build; queued items wait for space",
                );
            }
        }
        Ok(allowed)
    }

    /// The free space on the disk of the sandbox the workers run in, read (`df` only) at most once
    /// per [`DISK_EVERY`], the last reading kept in between. With no item `running` and no room,
    /// what is safe to remove is pruned first, so at most once per [`DISK_EVERY`] too. `None`
    /// while there is no sandbox to read: the host, or before a worker has started it.
    fn free_space(&mut self, running: usize) -> Option<u64> {
        if let Some((at, space)) = self.disk_read {
            if at.elapsed() < DISK_EVERY {
                return space;
            }
        }
        if self.sandbox.is_none() {
            self.sandbox =
                crate::mestari::agent::running_sandbox(self.home, self.repo, self.backend);
        }
        let mut space = self.sandbox.as_ref().and_then(|s| s.free_space());
        if let Some(sandbox) = self.sandbox.as_ref().filter(|_| running == 0) {
            if !has_room(space) {
                sandbox.prune();
                space = sandbox.free_space();
            }
        }
        self.disk_read = Some((Instant::now(), space));
        space
    }
}
