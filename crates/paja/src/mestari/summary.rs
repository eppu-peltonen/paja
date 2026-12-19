//! What a run is about to do, said on stderr before the first agent starts.

use super::land::{self, ci::mode::CI_FILE};
use super::{progress, CiMode};
use crate::forge::RepoSettings;
use crate::jono::WorkItem;
use crate::sandbox::Backend;

/// What a run is about to do, on stderr, before the first agent starts.
pub(super) fn summary(item: &WorkItem, target: &RepoSettings, ci: CiMode, backend: Backend) {
    progress(&format!("repository: {}", item.repo));
    progress(&format!("item: #{} {}", item.number, item.title));
    let method = target
        .merge_method()
        .map_or("no merge method allowed, so landing escalates", land::by);
    progress(&format!(
        "merges into: {} (default branch), {method}",
        target.branch
    ));
    progress(&match ci {
        CiMode::Required => "CI: required before landing".to_string(),
        CiMode::None => format!(
            "CI: not required ({CI_FILE} says none); Vasara's checks and the reviewers decide"
        ),
    });
    progress(backend.summary(crate::sandbox::agent_reach().is_some()));
}
