//! A run's part in a plan made by Mestari's interview: after the queue's sync, when every filed
//! issue of the current milestone is closed, the next milestone's items are filed with the work
//! label, then one more work issue that records their numbers in `docs/plan.md`'s Milestones
//! section, which Mestari builds, reviews and lands like any docs change
//! (`interview::file_next_milestone`). Nothing waits for the person. A failure here never stops
//! the run: it is told on stderr, and the next run files what is still missing.
//!
//! Used by: `sync`'s `synced`, for the one-shot run, `--every` and the pool alike.

use std::path::Path;

use anyhow::Result;

use crate::forge::GhForge;
use crate::home::Home;
use crate::jono::Labels;
use crate::mestari::interview;
use crate::mestari::progress::progress;

/// File the next milestone of the plan of `name` (`owner/name`, the checkout `repo`'s), with its
/// plan update, when one is due; on failure, say so on stderr.
pub(super) fn file_due(home: &Home, repo: &Path, name: &str, labels: &Labels) {
    if let Err(err) = try_file_due(home, repo, name, labels) {
        progress(&format!(
            "filing the next milestone of {name}'s plan stopped: {err:#}; the next `paja run` \
             files what is missing"
        ));
    }
}

fn try_file_due(home: &Home, repo: &Path, name: &str, labels: &Labels) -> Result<()> {
    let ok = crate::ahjo::untampered(home, repo)?;
    let forge = GhForge::new(home, &ok);
    let Some(next) = interview::file_next_milestone(home, &forge, name, &labels.work)? else {
        return Ok(());
    };
    let numbers: Vec<String> = next
        .issues
        .iter()
        .map(|i| format!("#{}", i.number))
        .collect();
    progress(&format!(
        "filed milestone {} of {}'s plan: {}, and #{} to record them in docs/plan.md",
        next.milestone,
        next.project,
        numbers.join(", "),
        next.plan_update.number
    ));
    Ok(())
}
