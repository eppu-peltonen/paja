//! Kaava as the person sees it: the harness files every agent works from, read from the default
//! branch of a checkout as last fetched (`paja run` fetches it before each item, `git fetch`
//! does too). `paja kaava`, its MCP tool and Paja Desk's factory strip show it. It only reads,
//! so it never disagrees with what `paja run` reads from the same commit.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::ahjo;
use crate::home::Home;
use leima::kaava::{File, Folder};

/// One file Kaava shows: one of Paja's own, read by Paja, or one of the standard's, read by
/// Leima (`leima::kaava::read`) from the folder the commit keeps it in.
#[derive(Debug, Clone, Copy)]
enum Shown {
    Own(&'static str),
    Standard(File),
}

/// The files that make up the harness, the ones `paja run` reads from the default branch, in
/// the order Paja Desk shows them.
const FILES: [Shown; 13] = [
    Shown::Own("CLAUDE.md"),
    Shown::Standard(File::Checks),
    Shown::Standard(File::HighRisk),
    Shown::Standard(File::Boundary),
    Shown::Standard(File::Structure),
    Shown::Own(crate::mestari::MODELS_FILE),
    Shown::Standard(File::Commands),
    Shown::Standard(File::Protected),
    Shown::Own(crate::jono::LABELS_FILE),
    Shown::Own(crate::jono::QUEUE_FILE),
    Shown::Own(crate::mestari::CI_FILE),
    Shown::Own(crate::posti::NOTIFY_FILE),
    Shown::Own(crate::sandbox::SETUP_FILE),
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
    /// The usage limits a run of the repository stops at, in percent of each window: the
    /// person's `session-limit` and `weekly-limit` settings, else the `window` lines of
    /// `.paja/models` on the default branch, else 90 and 95.
    pub limits: Limits,
    /// The safety boundary: the path prefixes `.paja/boundary` lists, whose changes land only
    /// once the person approves them. Empty when the file is missing or lists none.
    pub boundary: Vec<String>,
    /// Whose labelled issues are work (`authors` in `.paja/queue`): `writers`, the default, or
    /// `anyone`. A file Paja can't read leaves the default; `paja run --check` reports it.
    pub authors: crate::jono::Authors,
}

/// The shares of the usage windows after which no new build starts.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Limits {
    pub session: u32,
    pub weekly: u32,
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
/// the models chosen in Paja's settings for the repository the checkout belongs to.
///
/// The name is the one Paja last recorded for this checkout (`paja work sync` and `paja run`
/// record it), read from the log so Kaava asks GitHub nothing. A checkout no sync has recorded
/// (a second clone, or one moved since) has no name here, so its Kaava shows the file's models
/// only; `paja work sync` in it records it. Paja Desk passes the name it shows instead.
pub fn summary(home: &Home, repo: &Path) -> Result<Kaava> {
    let events = home.events().read_all()?;
    let name = checkout_name(&events, repo);
    summary_with(&events, home, repo, name.as_deref())
}

/// The repository (`owner/name`) of the latest checkout recorded in `events` that is the same
/// repository as `repo`, if any. Recorded paths that are gone or no longer a checkout are
/// skipped.
fn checkout_name(events: &[crate::events::Event], repo: &Path) -> Option<String> {
    let key = ahjo::repo_key(repo).ok()?;
    events
        .iter()
        .rev()
        .filter(|e| e.kind == crate::jono::EV_CHECKOUT)
        .find_map(|e| {
            let (name, path) = (e.data["repo"].as_str()?, e.data["path"].as_str()?);
            let path = Path::new(path);
            (path.is_dir() && ahjo::repo_key(path).is_ok_and(|k| k == key))
                .then(|| name.to_string())
        })
}

/// [`summary`] with the models chosen for the repository `name` (`owner/name`), or none.
pub fn summary_for(home: &Home, repo: &Path, name: Option<&str>) -> Result<Kaava> {
    summary_with(&home.events().read_all()?, home, repo, name)
}

fn summary_with(
    events: &[crate::events::Event],
    home: &Home,
    repo: &Path,
    name: Option<&str>,
) -> Result<Kaava> {
    let ok = ahjo::untampered(home, repo)?;
    // One commit for every file, so a fetch in between can't mix two.
    let tip = ahjo::default_branch(&ok)?;
    if tip.is_none() {
        // Without a default branch every file is Paja's default, unless the checkout has an
        // origin, which says what to fetch. This read is only for that error: with no default
        // branch it reads nothing.
        ahjo::show_on_default_branch(&ok, "CLAUDE.md")?;
    }
    // The standard is Leima's to read, from the same commit; Paja reads its own files.
    let standard = match &tip {
        Some((commit, branch)) => Some(leima::kaava::read(ok.path(), commit, branch)?),
        None => None,
    };
    let mut files = Vec::new();
    let mut roles = Vec::new();
    let mut models_text = None;
    let mut authors = crate::jono::Authors::default();
    for shown in FILES {
        let path = match shown {
            Shown::Standard(file) => {
                files.push(standard_file(standard.as_ref(), file));
                continue;
            }
            Shown::Own(path) => path,
        };
        let text = match &tip {
            Some((commit, branch)) => ahjo::show_at(ok.path(), commit, path)
                .with_context(|| format!("reading {path} from {branch}, the default branch"))?,
            None => None,
        };
        let mut count = text.as_deref().map_or(0, |t| entries(path, t));
        if path == crate::mestari::MODELS_FILE {
            roles = text.as_deref().map(models_roles).unwrap_or_default();
            count = roles.len();
            models_text = text.clone();
        }
        if path == crate::jono::QUEUE_FILE {
            let rules = text.as_deref().map(crate::jono::QueueRules::parse);
            if let Some(Ok(rules)) = rules {
                authors = rules.authors;
            }
        }
        files.push(KaavaFile {
            path: path.to_string(),
            present: text.is_some(),
            entries: count,
        });
    }
    let boundary = standard.map(|kaava| kaava.boundary).unwrap_or_default();
    if let Some(name) = name {
        let chosen = crate::settings::model_choices(events, name);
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
    let settings = crate::settings::Settings::from_events(events);
    let limits = limits_of(
        models_text.as_deref(),
        tip.as_ref().map_or("main", |(_, b)| b.as_str()),
        &settings,
    );
    let (commit, branch) = tip.unzip();
    Ok(Kaava {
        commit,
        branch,
        files,
        roles,
        limits,
        boundary,
        authors,
    })
}

/// `file` of the standard as Kaava shows it: where it is (in `.paja/` without a default
/// branch), whether the commit has it, and its entries, from the list Leima read.
fn standard_file(standard: Option<&leima::kaava::Kaava>, file: File) -> KaavaFile {
    let Some(kaava) = standard.filter(|kaava| kaava.has(file)) else {
        return KaavaFile {
            path: standard.map_or_else(|| file.path_in(Folder::Paja), |kaava| kaava.path(file)),
            present: false,
            entries: 0,
        };
    };
    let entries = match file {
        File::Checks => kaava.checks.len(),
        File::Quick => kaava.quick.len(),
        File::Structure => kaava.structure.len(),
        File::Protected => kaava.protected.len(),
        File::HighRisk => kaava.high_risk.len(),
        File::Boundary => kaava.boundary.len(),
        // Every line names a program the builder may run.
        File::Commands => kaava.commands.builder.len(),
    };
    KaavaFile {
        path: kaava.path(file),
        present: true,
        entries,
    }
}

/// The shares a run judges by (`Models::window_shares`): the settings, else the file's `window`
/// lines, else the defaults. A file Paja can't read leaves the settings and the defaults;
/// `paja run --check` reports the file itself.
fn limits_of(models: Option<&str>, branch: &str, settings: &crate::settings::Settings) -> Limits {
    let shares = models
        .and_then(|text| crate::mestari::Models::parse_on(text, branch).ok())
        .map_or(
            crate::mestari::WindowShares {
                session: settings.session_limit_or(None),
                weekly: settings.weekly_limit_or(None),
            },
            |models| models.window_shares(settings),
        );
    Limits {
        session: shares.session,
        weekly: shares.weekly,
    }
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
        if crate::settings::ROLES.contains(&role) && !roles.iter().any(|r| r.role == role) {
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
    if !kaava.boundary.is_empty() {
        line.push_str(&format!(
            "\n  the person approves changes to: {}",
            kaava.boundary.join(", ")
        ));
    }

    line.push_str(&format!("\n  queue: {}", kaava.authors.line()));
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout(seq: u64, repo: &str, path: &Path) -> crate::events::Event {
        crate::events::Event {
            v: crate::events::EVENT_VERSION,
            seq,
            ts_ms: seq,
            kind: crate::jono::EV_CHECKOUT.to_string(),
            data: serde_json::json!({ "repo": repo, "path": path.to_str().unwrap() }),
        }
    }

    #[test]
    fn a_checkouts_name_is_the_latest_one_recorded_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let (app, other, gone) = (
            dir.path().join("app"),
            dir.path().join("other"),
            dir.path().join("gone"),
        );
        for repo in [&app, &other] {
            std::fs::create_dir_all(repo).unwrap();
            let out = std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(repo)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        // Renamed on GitHub: the newer name wins, whatever the alphabet says.
        let events = [
            checkout(1, "acme/zebra", &app),
            checkout(2, "acme/lib", &other),
            checkout(3, "acme/app", &app),
            checkout(4, "acme/old", &gone),
        ];
        assert_eq!(checkout_name(&events, &app).as_deref(), Some("acme/app"));
        assert_eq!(checkout_name(&events, &other).as_deref(), Some("acme/lib"));
        // A path that is gone, or one never recorded, has no name.
        let fresh = dir.path().join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        assert_eq!(checkout_name(&events, &fresh), None);
        assert_eq!(checkout_name(&events[3..], &app), None);
    }

    #[test]
    fn entries_skip_blank_lines_and_comments_but_not_in_claude_md() {
        assert_eq!(
            entries(".paja/checks", "# c\n\ncargo test\n  cargo fmt\n"),
            2
        );
        assert_eq!(entries("CLAUDE.md", "# Title\n\ntext\n"), 2);
    }

    #[test]
    fn the_limits_are_the_settings_then_the_files_window_lines_then_the_defaults() {
        let none = crate::settings::Settings::default();
        let lim = |text: Option<&str>, s: &crate::settings::Settings| {
            let l = limits_of(text, "main", s);
            (l.session, l.weekly)
        };
        assert_eq!(lim(None, &none), (90, 95));
        assert_eq!(lim(Some("window 50\nwindow weekly 60\n"), &none), (50, 60));
        let set = crate::settings::Settings {
            session_limit: Some(70),
            ..Default::default()
        };
        assert_eq!(lim(Some("window 50\nwindow weekly 60\n"), &set), (70, 60));
        // A file Paja can't read is left to the settings and the defaults.
        assert_eq!(lim(Some("window banana\n"), &set), (70, 95));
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
