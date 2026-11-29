//! Kaava as the person sees it: what every agent works from, read from the default branch of a
//! checkout. `paja kaava`, its MCP tool and Paja Desk's factory strip show it. It only reads,
//! so it never disagrees with what `paja run` reads from the same branch.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::ahjo;
use crate::home::Home;

/// The files that make up the harness, in the order Paja Desk shows them.
pub const FILES: [&str; 6] = [
    "CLAUDE.md",
    crate::mestari::CHECKS_FILE,
    crate::mestari::HIGH_RISK_FILE,
    crate::mestari::MODELS_FILE,
    crate::hook::COMMANDS_FILE,
    ".paja/labels",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Kaava {
    /// The default branch's commit the files were read from, None without a default branch.
    pub commit: Option<String>,
    /// The default branch as Paja names it (`origin/main`).
    pub branch: Option<String>,
    pub files: Vec<KaavaFile>,
    /// The agent roles `.paja/models` names, in its order, with the model each runs on.
    pub roles: Vec<Role>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Role {
    pub role: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KaavaFile {
    pub path: String,
    /// Whether the file is on the default branch; a missing one means Paja's defaults.
    pub present: bool,
    /// Its lines that aren't blank or `#` comments (for `CLAUDE.md`, every non-blank line;
    /// for `.paja/models`, its roles).
    pub entries: usize,
}

/// What every agent of the checkout at `repo` works from, read from its default branch.
pub fn summary(home: &Home, repo: &Path) -> Result<Kaava> {
    let ok = ahjo::untampered(home, repo)?;
    let (commit, branch) = match ahjo::default_branch(&ok)? {
        Some((commit, branch)) => (Some(commit), Some(branch)),
        None => (None, None),
    };
    let mut files = Vec::new();
    let mut roles = Vec::new();
    for path in FILES {
        let text = ahjo::show_on_default_branch(&ok, path)?;
        let mut count = text.as_deref().map_or(0, |t| entries(path, t));
        if path == crate::mestari::MODELS_FILE {
            roles = text.as_deref().map(models_roles).unwrap_or_default();
            count = roles.len();
        }
        files.push(KaavaFile {
            path: path.to_string(),
            present: text.is_some(),
            entries: count,
        });
    }
    Ok(Kaava {
        commit,
        branch,
        files,
        roles,
    })
}

fn entries(path: &str, text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && (path == "CLAUDE.md" || !l.starts_with('#')))
        .count()
}

/// The roles of a `.paja/models` text and their models, the first line of each role, leaving
/// out `max-turns` lines. `paja run` checks the file; this only shows it.
fn models_roles(text: &str) -> Vec<Role> {
    let mut roles: Vec<Role> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(role), Some(model)) = (words.next(), words.next()) else {
            continue;
        };
        if role != "max-turns" && !roles.iter().any(|r| r.role == role) {
            roles.push(Role {
                role: role.to_string(),
                model: model.to_string(),
            });
        }
    }
    roles
}

/// One line for the terminal: `main 4516e2f: CLAUDE.md · checks 3 · ...`.
pub fn describe(kaava: &Kaava) -> String {
    let at = match (&kaava.branch, &kaava.commit) {
        (Some(branch), Some(commit)) => format!("{branch} {}", &commit[..commit.len().min(7)]),
        _ => "no default branch".to_string(),
    };
    let parts: Vec<String> = kaava
        .files
        .iter()
        .map(|f| {
            let name = f.path.trim_start_matches(".paja/");
            match (f.present, f.path.as_str()) {
                (false, _) => format!("{name} (default)"),
                (true, "CLAUDE.md") => name.to_string(),
                (true, _) => format!("{name} {}", f.entries),
            }
        })
        .collect();
    let mut line = format!("every agent works from {at}: {}", parts.join(" · "));
    if !kaava.roles.is_empty() {
        let roles: Vec<String> = kaava
            .roles
            .iter()
            .map(|r| format!("{} {}", r.role, r.model))
            .collect();
        line.push_str(&format!("\n  roles: {}", roles.join(", ")));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_skip_blank_lines_and_comments_but_not_in_claude_md() {
        assert_eq!(
            entries(".paja/checks", "# c\n\ncargo test\n  cargo fmt\n"),
            2
        );
        assert_eq!(entries("CLAUDE.md", "# Title\n\ntext\n"), 2);
    }

    #[test]
    fn roles_come_once_each_with_their_model_and_max_turns_is_left_out() {
        let text = "# models\nbuild opus\nreview sonnet medium\nbuild haiku\nmax-turns build 80\n";
        let roles: Vec<(String, String)> = models_roles(text)
            .into_iter()
            .map(|r| (r.role, r.model))
            .collect();
        assert_eq!(
            roles,
            [
                ("build".into(), "opus".into()),
                ("review".into(), "sonnet".into())
            ]
        );
    }
}
