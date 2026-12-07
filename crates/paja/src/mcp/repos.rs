//! The tools of the repositories Paja knows: adding one by syncing its checkout (`work_sync`),
//! and taking a stale one off the lists (`repo_remove`).

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};

use super::args::{RepoArgs, RepoNameArgs};
use super::{call, on_checkout, PajaMcp};

#[tool_router(router = repos_router, vis = "pub(super)")]
impl PajaMcp {
    #[tool(
        description = "Jono: import open GitHub issues with the repository's work label (.paja/labels on the default branch, factory when missing) into the work queue (uses gh). Removes the clean environment (worktree, not branch) of a parked item whose issue was closed, listed under freed; one it keeps is listed under kept with the reason. A labelled issue whose author can't write to the repository isn't work (authors in .paja/queue): it is listed under not_trusted with the fix, and Posti tells the person once. Before importing, a repository this checkout's folder was recorded under that GitHub now calls the checkout's repository (renamed or moved) is recorded as repo.renamed and listed under renamed as {from, to}: its items, runs and settings read under the new name from then on."
    )]
    async fn work_sync(&self, Parameters(args): Parameters<RepoArgs>) -> Result<String, String> {
        on_checkout(&self.home, args.repo, crate::mestari::sync).await
    }

    #[tool(
        description = "Take a repository off Paja's lists (paja repo remove): Paja Desk's repository list and every list of all repositories' items, as for one that was deleted. Recorded as repo.removed; its events stay, and a sync in its checkout brings it back. Returns {repo, removed: true}. A repository Paja has no work item or checkout of is an error."
    )]
    async fn repo_remove(
        &self,
        Parameters(args): Parameters<RepoNameArgs>,
    ) -> Result<String, String> {
        let home = self.home.clone();
        call(move || {
            let removed = crate::jono::remove(&home, &args.repo)?;
            Ok(serde_json::json!({ "repo": removed.repo, "removed": true }))
        })
        .await
    }
}
