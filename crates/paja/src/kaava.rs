//! Kaava as the person sees it: the harness files every agent works from, read from the default
//! branch of a checkout as last fetched (`paja run` fetches it before each item, `git fetch`
//! does too). `paja kaava`, its MCP tool and Paja Desk's factory strip show it. It only reads,
//! so it never disagrees with what `paja run` reads from the same commit.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::ahjo;
use crate::home::Home;

/// The files that make up the harness, the ones `paja run` reads from the default branch, in
/// the order Paja Desk shows them.
pub const FILES: [&str; 10] = [
    "CLAUDE.md",
    crate::mestari::CHECKS_FILE,
    crate::mestari::HIGH_RISK_FILE,
    crate::mestari::MODELS_FILE,
    crate::hook::COMMANDS_FILE,
    crate::jono::LABELS_FILE,
    crate::jono::QUEUE_FILE,
    crate::mestari::CI_FILE,
    crate::posti::NOTIFY_FILE,
    crate::sandbox::SETUP_FILE,
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Kaava {
    /// The default branch's commit the files were read from, None without a default branch.
    pub commit: Option<String>,
    /// The default branch as Paja names it (`origin/main`).
    pub branch: Option<String>,
    pub files: Vec<KaavaFile>,
    /// The agent roles `.paja/models` names, in its order, then those only Paja's settings
    /// choose a model for, each with the model it runs on.
    pub roles: Vec<Role>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Role {
    pub role: String,
    /// The model the role runs on: the person's choice in Paja's settings when there is one,
    /// else the file's.
    pub model: String,
    /// Where the model comes from: `models` (the file) or `settings`.
    pub set_in: &'static str,
    /// The file's model for the role, when it names one.
    pub file_model: Option<String>,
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

/// What every agent of the checkout at `repo` works from, read from its default branch, with
/// the models chosen in Paja's settings for the repository its last `paja work sync` named.
pub fn summary(home: &Home, repo: &Path) -> Result<Kaava> {
    let name = checkout_name(home, repo)?;
    summary_for(home, repo, name.as_deref())
}

/// The repository (`owner/name`) whose last recorded checkout is the same repository as
/// `repo`, if any. Read from the log, so it asks GitHub nothing.
fn checkout_name(home: &Home, repo: &Path) -> Result<Option<String>> {
    let Ok(key) = ahjo::repo_key(repo) else {
        return Ok(None);
    };
    let mut latest = std::collections::BTreeMap::new();
    for event in home.events().read_all()? {
        if event.kind != crate::jono::EV_CHECKOUT {
            continue;
        }
        if let (Some(name), Some(path)) = (event.data["repo"].as_str(), event.data["path"].as_str())
        {
            latest.insert(name.to_string(), path.to_string());
        }
    }
    Ok(latest.into_iter().find_map(|(name, path)| {
        let path = Path::new(&path);
        (path.is_dir() && ahjo::repo_key(path).is_ok_and(|k| k == key)).then_some(name)
    }))
}

/// [`summary`] with the models chosen for the repository `name` (`owner/name`), or none.
pub fn summary_for(home: &Home, repo: &Path, name: Option<&str>) -> Result<Kaava> {
    let ok = ahjo::untampered(home, repo)?;
    // One commit for every file, so a fetch in between can't mix two.
    let tip = ahjo::default_branch(&ok)?;
    if tip.is_none() {
        // Without a default branch every file is Paja's default, unless the checkout has an
        // origin, which says what to fetch. This read is only for that error: with no default
        // branch it reads nothing.
        ahjo::show_on_default_branch(&ok, FILES[0])?;
    }
    let mut files = Vec::new();
    let mut roles = Vec::new();
    for path in FILES {
        let text = match &tip {
            Some((commit, branch)) => ahjo::show_at(ok.path(), commit, path)
                .with_context(|| format!("reading {path} from {branch}, the default branch"))?,
            None => None,
        };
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
    if let Some(name) = name {
        let chosen = crate::settings::model_choices(&home.events().read_all()?, name);
        for (role, choice) in chosen {
            match roles.iter_mut().find(|r| r.role == role) {
                Some(shown) => {
                    shown.model = choice.model;
                    shown.set_in = "settings";
                }
                None => roles.push(Role {
                    role,
                    model: choice.model,
                    set_in: "settings",
                    file_model: None,
                }),
            }
        }
    }
    let (commit, branch) = tip.unzip();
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

/// The roles of a `.paja/models` text and their models, the first line of each role. Lines
/// that aren't a role (`max-turns`, `window`, `fallback`) and roles `paja run` doesn't know,
/// which it skips, are left out. `paja run` checks the file; this only shows it.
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
        if crate::mestari::ROLES.contains(&role) && !roles.iter().any(|r| r.role == role) {
            roles.push(Role {
                role: role.to_string(),
                model: model.to_string(),
                set_in: "models",
                file_model: Some(model.to_string()),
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
            .map(|r| match r.set_in {
                "settings" => format!("{} {} (settings)", r.role, r.model),
                _ => format!("{} {}", r.role, r.model),
            })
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
    fn roles_come_once_each_with_their_model_and_settings_and_unknown_roles_are_left_out() {
        let text = "# models\nbuild opus\nreview sonnet medium\nbuild haiku\nmax-turns build 80\n\
                    window 50\nfallback sonnet\nbuidl opus\n";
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
