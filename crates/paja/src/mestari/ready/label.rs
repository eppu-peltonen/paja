//! Jono's work label: the one `.paja/labels` on the default branch names (Paja's default when
//! it names none) must exist on GitHub, or no issue can be queued.

use std::path::Path;

use serde_json::Value;

use super::{failed, ok, show, Check, Name, Part};
use crate::jono;

const WORK_LABEL: Name = (Part::Jono, "work label");

/// Whether the work label `commit` names exists, asked through `gh_in_repo` (`gh` by name).
pub(super) fn work_label(
    repo: &Path,
    commit: &str,
    gh: &str,
    gh_in_repo: &dyn Fn(&[&str]) -> Result<String, String>,
) -> Check {
    let labels = match show(repo, commit, jono::LABELS_FILE) {
        Ok(text) => jono::Labels::parse(&text.unwrap_or_default()).map_err(|e| format!("{e:#}")),
        Err(err) => Err(err),
    };
    let label = match labels {
        Ok(labels) => labels.work,
        Err(err) => {
            return failed(
                WORK_LABEL,
                err,
                format!("fix {} on the default branch", jono::LABELS_FILE),
            )
        }
    };
    let found = gh_in_repo(&["label", "list", "--json", "name", "--limit", "1000"]).map(|out| {
        serde_json::from_str::<Value>(&out).ok().is_some_and(|v| {
            v.as_array().is_some_and(|all| {
                all.iter()
                    .any(|l| l["name"].as_str() == Some(label.as_str()))
            })
        })
    });
    match found {
        Ok(true) => ok(WORK_LABEL, format!("`{label}` exists")),
        Ok(false) => failed(
            WORK_LABEL,
            format!("the repository has no `{label}` label"),
            format!("run `{gh} label create {label}`"),
        ),
        Err(err) => failed(
            WORK_LABEL,
            err,
            "check `gh auth status` and that `origin` is a GitHub repository you can reach",
        ),
    }
}
