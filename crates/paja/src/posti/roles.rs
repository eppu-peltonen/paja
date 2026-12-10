//! The notice that `.paja/models` names roles this Paja doesn't know, told once per role.

use std::path::Path;

use super::{send, Notice, EV_FAILED, EV_SENT, LIMIT};
use crate::home::Home;

/// The most characters a notice shows of one role, escaped, and the most roles it lists; the
/// rest are counted. So a notice's arguments and push body stay small whatever main's file
/// holds.
const ROLE_SHOWN: usize = 64;
const ROLES_SHOWN: usize = 10;

/// A role as a notice shows it: quoted and escaped at least as much as the run's warning, so a
/// control character in the file never reaches a terminal or a phone, and cut after
/// `ROLE_SHOWN` escaped characters, never inside one character's escape.
pub(super) fn shown_role(role: &str) -> String {
    let mut shown = String::new();
    for c in role.chars() {
        // Escaped as `{:?}` escapes a one-character string: a quote `'` stays plain.
        let quoted = format!("{:?}", c.to_string());
        let escaped = &quoted[1..quoted.len() - 1];
        if shown.chars().count() + escaped.chars().count() > ROLE_SHOWN {
            return format!("\"{shown}\"…");
        }
        shown.push_str(escaped);
    }
    format!("\"{shown}\"")
}

impl Notice {
    /// `.paja/models` on `branch` names roles this Paja doesn't know, so their lines are
    /// skipped.
    pub fn skipped_roles(repo: &str, branch: &str, roles: &[String]) -> Self {
        let mut shown: Vec<String> = roles
            .iter()
            .take(ROLES_SHOWN)
            .map(|r| shown_role(r))
            .collect();
        if roles.len() > ROLES_SHOWN {
            shown.push(format!("and {} more", roles.len() - ROLES_SHOWN));
        }
        let (named, these) = if roles.len() == 1 {
            (format!("a line for role {}", shown[0]), "the role runs")
        } else {
            (
                format!("lines for roles {}", shown.join(", ")),
                "the roles run",
            )
        };
        Self {
            repo: Some(repo.to_string()),
            number: None,
            kind: "skipped_role",
            subject: Some(roles.to_vec()),
            title: format!("Paja: {repo} names a role this Paja doesn't know"),
            text: format!(
                ".paja/models on {branch} has {named}, which this Paja skips, so {these} on \
                 the default model or turn cap. If a role is new, install the newer Paja; if it \
                 is a typo, fix the line."
            ),
        }
    }
}

/// Tell the person, in one notice, of the roles in `skipped` (the `.paja/models` roles this
/// Paja doesn't know) that no earlier notice for `repo` named, so a factory left unattended
/// hears of them without anyone running `paja run --check`. A notice that was tried counts,
/// delivered or not, so a channel that is down doesn't bring the same notice back at every
/// pass. Posti's lock for `repo` is held from reading the log until the notice is recorded, so
/// processes starting together (a pool's workers) send it once; a process that can't get it in
/// time leaves the notice to the next pass.
pub fn skipped_roles(home: &Home, checkout: &Path, repo: &str, branch: &str, skipped: &[String]) {
    if skipped.is_empty() {
        return;
    }
    let Ok(Some(_lock)) = home.posti_lock_within(repo, LIMIT) else {
        return;
    };
    let told = told_roles(home, repo);
    let new: Vec<String> = skipped
        .iter()
        .filter(|r| !told.contains(*r))
        .cloned()
        .collect();
    if !new.is_empty() {
        send(home, checkout, &Notice::skipped_roles(repo, branch, &new));
    }
}

/// The roles earlier `skipped_role` notices for `repo` named, from the log. A log that can't be
/// read tells nothing, so the notice goes (again, at worst).
fn told_roles(home: &Home, repo: &str) -> Vec<String> {
    let Ok(events) = home.events().read_all() else {
        return Vec::new();
    };
    events
        .iter()
        .filter(|e| e.kind == EV_SENT || e.kind == EV_FAILED)
        .filter(|e| e.data["kind"] == "skipped_role" && e.data["repo"] == repo)
        .filter_map(|e| e.data["subject"].as_array())
        .flatten()
        .filter_map(|r| r.as_str().map(str::to_string))
        .collect()
}
