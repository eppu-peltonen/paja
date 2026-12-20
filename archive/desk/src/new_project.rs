//! Paja Desk's New project: Mestari's planning interview (`paja project start`, `answer`, `show`
//! and `make`) and `paja init --connect` for a person with no terminal, and the checks the form
//! makes before any runs. Each function returns the JSON the window shows; the rules are the
//! core's (`paja::init`, `paja::mestari::interview`), and the window's `view.js` decides what to
//! show from them.

use std::path::{Path, PathBuf};

use paja::home::Home;
use serde_json::{json, Map, Value};

/// The event that carries each progress line of a round, a plan or a project being made to the
/// window.
pub const PROGRESS: &str = "paja://init-progress";

/// What the core would refuse in New project's Start step, before anything runs:
/// `{suggested_folder, target, errors}`. `errors` maps `name`, `folder` and `spec` to the words
/// for each value refused (the core's for the name and the project's folder); a field left empty
/// is not judged (the window says what an empty one needs). `target` is `<folder>/<name>`, where
/// the project goes, once both are given; `suggested_folder` the folder of the newest checkout
/// Paja remembers, null when there is none.
pub fn check_in(home: &Home, name: &str, folder: &str, spec: &str) -> Value {
    let (name, folder, spec) = (name.trim(), folder.trim(), spec.trim());
    let mut errors = Map::new();
    let mut refuse = |field: &str, err: anyhow::Error| {
        errors.insert(field.to_string(), json!(format!("{err:#}")));
    };
    if !name.is_empty() {
        if let Err(err) = paja::init::check_name(name) {
            refuse("name", err);
        }
    }
    let target = (!name.is_empty() && !folder.is_empty()).then(|| Path::new(folder).join(name));
    if !folder.is_empty() {
        if let Err(err) = check_folder(Path::new(folder), target.as_deref()) {
            refuse("folder", err);
        }
    }
    if !spec.is_empty() {
        if let Err(err) = check_spec(Path::new(spec)) {
            refuse("spec", err);
        }
    }
    json!({
        "suggested_folder": suggested_folder(home),
        "target": target,
        "errors": errors,
    })
}

/// The folder the project goes in: a full path that, when it exists, is a folder, and in which
/// `target` is free for the project.
fn check_folder(folder: &Path, target: Option<&Path>) -> anyhow::Result<()> {
    if !folder.is_absolute() {
        anyhow::bail!(
            "{} is not a full path; give the whole path of the folder, as Repositories' checkout \
             folder takes it",
            folder.display()
        );
    }
    if folder.exists() && !folder.is_dir() {
        anyhow::bail!("{} is a file; give a folder", folder.display());
    }
    match target {
        Some(target) => paja::init::check_target(target),
        None => Ok(()),
    }
}

/// The spec: the full path of a Markdown file, since Desk has no folder of its own to read a
/// relative one from. The interview reads it, and refuses one it can't read, an empty one and
/// one too long, in its own words.
fn check_spec(spec: &Path) -> anyhow::Result<()> {
    if !spec.is_absolute() {
        anyhow::bail!(
            "{} is not a full path; give the whole path of your spec's `.md` file",
            spec.display()
        );
    }
    let markdown = spec
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if !markdown {
        anyhow::bail!(
            "{} is not a Markdown file; give the full path of a `.md` file",
            spec.display()
        );
    }
    Ok(())
}

/// The folder of the newest checkout Paja remembers (`paja work sync` records it), where a new
/// project likely goes too.
fn suggested_folder(home: &Home) -> Option<PathBuf> {
    let newest = paja::jono::newest_checkout(home).ok()??;
    newest.parent().map(Path::to_path_buf)
}

/// What New project's Start step gives `paja project start`, as typed.
pub struct Start<'a> {
    pub name: &'a str,
    /// The folder the project goes in, as `<folder>/<name>`.
    pub folder: &'a str,
    /// What the person is building, in their words; may be empty when `spec` is given.
    pub about: &'a str,
    /// The full path of their spec's `.md` file, or empty.
    pub spec: &'a str,
    /// Their preferred languages or frameworks, separated by commas, or empty.
    pub prefer: &'a str,
}

/// Start Mestari's planning interview as `paja project start` does, handing `on_line` each
/// progress line: its first round as `paja --json project show` prints the interview, or
/// `{error}`. A form the core would refuse is refused before anything runs.
pub fn start_in(home: &Home, form: &Start, on_line: impl Fn(&str) + 'static) -> Value {
    let (name, folder) = (form.name.trim(), form.folder.trim());
    let (about, spec) = (form.about.trim(), form.spec.trim());
    let required = [("name", name), ("folder", folder)];
    if let Some((field, _)) = required.iter().find(|(_, v)| v.is_empty()) {
        return json!({ "error": format!("New project needs a {field}; fill it in, then start planning") });
    }
    if about.is_empty() && spec.is_empty() {
        return json!({ "error": "Say what you are building, or give your spec's .md file, then start planning" });
    }
    let checked = check_in(home, name, folder, spec);
    if let Some(refused) = checked["errors"]
        .as_object()
        .and_then(|e| e.values().next())
    {
        return json!({ "error": refused });
    }
    let folder = PathBuf::from(folder);
    let options = paja::init::ProjectOptions {
        name: name.to_string(),
        dir: Some(folder.join(name)),
        about: (!about.is_empty()).then(|| about.to_string()),
        spec: (!spec.is_empty()).then(|| PathBuf::from(spec)),
        prefer: paja::init::split_preferences(form.prefer),
    };
    paja::mestari::listening(on_line, || {
        paja::init::start_project(home, &folder, options)
    })
    .and_then(|interview| Ok(serde_json::to_value(interview)?))
    .unwrap_or_else(crate::error)
}

/// Answer the open round of interview `name` with `answers` (`paja project answer`'s JSON),
/// handing `on_line` each progress line: the next round, or the plan, as `paja --json project
/// show` prints the interview, or `{error}`.
pub fn answer_in(
    home: &Home,
    name: &str,
    answers: &Value,
    on_line: impl Fn(&str) + 'static,
) -> Value {
    paja::mestari::listening(on_line, || {
        paja::mestari::interview::answer(home, name, answers)
    })
    .and_then(|interview| Ok(serde_json::to_value(interview)?))
    .unwrap_or_else(crate::error)
}

/// Make interview `name`'s planned project as `paja project make` does, or with a `note` send
/// the plan back to Mestari, handing `on_line` each progress line: `{interview, project}` as
/// `paja --json project make` prints it (`project` null after a note), or `{error}`. An empty
/// note is no note.
pub fn make_in(
    home: &Home,
    name: &str,
    note: Option<&str>,
    on_line: impl Fn(&str) + 'static,
) -> Value {
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    paja::mestari::listening(on_line, || paja::init::make_project(home, name, note))
        .and_then(|made| Ok(serde_json::to_value(made)?))
        .unwrap_or_else(crate::error)
}

/// The interview New project reopens at, read from the log as `paja --json project show` with
/// no name prints it: `{interview}`, null before any was started.
pub fn open_in(home: &Home) -> Value {
    paja::mestari::interview::newest(home)
        .map(|interview| json!({ "interview": interview }))
        .unwrap_or_else(crate::error)
}

/// The projects New project made that aren't connected to GitHub yet, as `paja --json project
/// unconnected` prints them: `[{name, dir, connected}]`; Repositories lists them, each with Connect to
/// GitHub.
pub fn unconnected_in(home: &Home) -> Value {
    paja::mestari::interview::unconnected(home)
        .and_then(|projects| Ok(serde_json::to_value(projects)?))
        .unwrap_or_else(crate::error)
}

/// Connect the local project at `path` to the GitHub repository the person created for it
/// (`owner/name` or its URL), as `paja init --connect` does, which files a planned project's
/// first issues, then add it as Repositories' Add does. Returns `{connected, added, add_error}`:
/// `connected` the report `paja --json init --connect` prints (its `issues` the plan's, filed),
/// `added` the sync's report, or `add_error` why the project couldn't be added; or `{error}`
/// when it wasn't connected.
pub fn connect_in(home: &Home, path: &str, repository: &str) -> Value {
    let (path, repository) = (path.trim(), repository.trim());
    if path.is_empty() || repository.is_empty() {
        return json!({ "error": "Connect needs the project's folder and its GitHub repository (owner/name or its URL)" });
    }
    if !Path::new(path).is_absolute() {
        return json!({ "error": format!("{path} is not a full path; give the project's folder as a full path") });
    }
    let connected = match paja::init::run_connect(home, Path::new(path), repository) {
        Ok(report) => report,
        Err(err) => return json!({ "error": format!("{err:#}") }),
    };
    let added = crate::repo_add_in(home, Path::new(&connected.directory));
    let add_error = added.get("error").cloned().unwrap_or(Value::Null);
    json!({
        "connected": connected,
        "added": if add_error.is_null() { added } else { Value::Null },
        "add_error": add_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    }

    fn core(err: anyhow::Error) -> Value {
        json!(format!("{err:#}"))
    }

    #[test]
    fn the_start_step_is_refused_in_the_cores_words_before_anything_runs() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        let shown = folder.display().to_string();
        let spec = dir.path().join("spec.MD").display().to_string();
        let fine = check_in(&home, "app", &shown, &spec);
        assert_eq!(fine["errors"], json!({}), "{fine}");
        assert_eq!(fine["target"], json!(folder.join("app")), "{fine}");
        assert_eq!(fine["suggested_folder"], Value::Null, "{fine}");

        let bad = check_in(&home, "my app", "src", "spec.txt");
        assert_eq!(
            bad["errors"]["name"],
            core(paja::init::check_name("my app").unwrap_err())
        );
        let relative = bad["errors"]["folder"].as_str().unwrap_or_default();
        assert!(relative.contains("not a full path"), "{bad}");
        let spec_error = bad["errors"]["spec"].as_str().unwrap_or_default();
        assert!(spec_error.contains("not a full path"), "{bad}");
        let notes = dir.path().join("notes.txt").display().to_string();
        let text = check_in(&home, "", "", &notes);
        let spec_error = text["errors"]["spec"].as_str().unwrap_or_default();
        assert!(spec_error.contains("not a Markdown file"), "{text}");

        // A clone folder that already holds something is the folder's error, as the core says it.
        std::fs::create_dir_all(folder.join("app")).unwrap();
        std::fs::write(folder.join("app").join("README.md"), "mine").unwrap();
        let taken = check_in(&home, "app", &shown, "");
        let target = paja::init::check_target(&folder.join("app")).unwrap_err();
        assert_eq!(taken["errors"]["folder"], core(target), "{taken}");
        // An empty field is the window's to judge.
        assert_eq!(check_in(&home, "", "", "")["errors"], json!({}));

        fn start<'a>(folder: &'a str, name: &'a str, about: &'a str, spec: &'a str) -> Start<'a> {
            Start {
                name,
                folder,
                about,
                spec,
                prefer: "rust, axum",
            }
        }
        let refused = start_in(&home, &start(&shown, "my app", "books", ""), |_| {});
        assert_eq!(
            refused,
            json!({ "error": core(paja::init::check_name("my app").unwrap_err()) })
        );
        let nothing = start_in(&home, &start(&shown, "books", " ", ""), |_| {});
        let error = nothing["error"].as_str().unwrap_or_default();
        assert!(error.contains("Say what you are building"), "{nothing}");
        // The interview reads the spec, and refuses one that isn't there in its own words.
        let missing = dir.path().join("gone.md").display().to_string();
        let unread = start_in(&home, &start(&shown, "books", "", &missing), |_| {});
        let error = unread["error"].as_str().unwrap_or_default();
        assert!(
            error.contains("gone.md") && error.contains("check the path"),
            "{unread}"
        );
        // Nothing ran: no interview, no event.
        assert!(home.events().read_all().unwrap().is_empty());
        assert_eq!(open_in(&home), json!({ "interview": null }));
    }

    #[test]
    fn the_suggested_folder_is_the_newest_remembered_checkouts() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let lock = home.lock().unwrap();
        for path in [
            dir.path().join("old").join("a"),
            dir.path().join("new").join("b"),
        ] {
            home.events()
                .append(
                    &lock,
                    paja::jono::EV_CHECKOUT,
                    json!({ "repo": "acme/a", "path": path }),
                )
                .unwrap();
        }
        drop(lock);
        let shown = check_in(&home, "", "", "");
        assert_eq!(shown["suggested_folder"], json!(dir.path().join("new")));
    }

    /// A home whose log holds interview `books`, started, then asked its first round, as
    /// `paja project start` records them.
    fn asked(dir: &Path) -> Home {
        use paja::mestari::interview::{EV_ASKED, EV_STARTED};
        let home = Home::at(dir.join("home")).unwrap();
        let lock = home.lock().unwrap();
        let started = json!({
            "name": "books",
            "dir": dir.join("src").join("books"),
            "about": "a reading list",
            "spec": null,
            "prefer": [],
        });
        let id = home
            .events()
            .append(&lock, EV_STARTED, started)
            .unwrap()
            .seq;
        let question = json!({
            "id": "q1", "title": "Who reads it?", "body": "B", "options": ["Me", "Friends"],
            "recommended": 1, "kind": "product", "requires": [],
        });
        let proposal = json!({ "questions": [question], "spec_answers": [] });
        let asked = json!({ "interview": id, "proposal": proposal, "step": null });
        home.events().append(&lock, EV_ASKED, asked).unwrap();
        home
    }

    #[test]
    fn new_project_reopens_at_the_round_the_log_records() {
        let dir = tempfile::tempdir().unwrap();
        let home = asked(dir.path());
        let opened = open_in(&home);
        let shown = paja::mestari::interview::show(&home, Some("books")).unwrap();
        assert_eq!(opened, json!({ "interview": shown }), "{opened}");
        assert_eq!(opened["interview"]["state"], "asking", "{opened}");
        assert_eq!(opened["interview"]["round"]["number"], 1, "{opened}");
        assert_eq!(
            opened["interview"]["round"]["questions"][0]["recommended"],
            1
        );
    }

    #[test]
    fn an_answer_or_a_make_the_core_refuses_is_its_error_and_runs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let home = asked(dir.path());
        let before = home.events().read_all().unwrap().len();
        let given = json!({ "q1": { "pick": 5 } });
        let refused = answer_in(&home, "books", &given, |_| {});
        let core_error = paja::mestari::interview::answer(&home, "books", &given).unwrap_err();
        assert_eq!(refused, json!({ "error": core(core_error) }));
        let early = make_in(&home, "books", Some("  "), |_| {});
        let core_error = paja::init::make_project(&home, "books", None).unwrap_err();
        assert_eq!(early, json!({ "error": core(core_error) }));
        let unknown = answer_in(&home, "films", &json!({}), |_| {});
        let error = unknown["error"].as_str().unwrap_or_default();
        assert!(error.contains("no interview named films"), "{unknown}");
        assert_eq!(home.events().read_all().unwrap().len(), before);
    }

    /// A local project `paja init --new` made in `<folder>/app`.
    #[cfg(unix)]
    fn made(home: &Home, folder: &Path) -> PathBuf {
        let options = paja::init::NewOptions {
            name: "app".to_string(),
            stack: "rust".to_string(),
            dir: Some(folder.join("app")),
        };
        let report = paja::init::run_new(home, folder, options).unwrap();
        PathBuf::from(report.directory)
    }

    /// An empty bare repository at `<folder>/app-origin.git`, which the fake `gh repo view` run in
    /// `project` names as `acme/app`'s.
    #[cfg(unix)]
    fn github_repository(folder: &Path, project: &Path) -> PathBuf {
        let bare = folder.join("app-origin.git");
        git(
            folder,
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        let url = folder.join("app-origin").display().to_string();
        let view = json!({
            "nameWithOwner": "acme/app",
            "url": url,
            "sshUrl": "git@github.com:acme/app.git",
            "isEmpty": true,
        });
        std::fs::write(project.join("name"), view.to_string()).unwrap();
        bare
    }

    #[cfg(unix)]
    #[test]
    fn a_local_project_is_connected_then_added() {
        crate::tests::fake_gh();
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        std::fs::create_dir_all(&folder).unwrap();
        let project = made(&home, &folder);

        // Connected to the repository the person made, it is added as Repositories' Add adds a
        // checkout: Desk knows where acme/app is now. No interview made it, so no issue is filed.
        let bare = github_repository(&folder, &project);
        let connected = connect_in(&home, &format!(" {} ", project.display()), " acme/app ");
        assert_eq!(connected["connected"]["repo"], "acme/app", "{connected}");
        assert_eq!(connected["connected"]["pushed"], true, "{connected}");
        assert_eq!(connected["connected"]["issues"], json!([]), "{connected}");
        assert_eq!(connected["add_error"], Value::Null, "{connected}");
        assert_eq!(connected["added"]["repo"], "acme/app", "{connected}");
        let pushed = std::process::Command::new("git")
            .args(["rev-parse", "--verify", "-q", "refs/heads/main"])
            .current_dir(&bare)
            .status()
            .unwrap();
        assert!(pushed.success());
        assert_eq!(
            paja::jono::known_checkouts(&home, "acme/app").unwrap(),
            std::slice::from_ref(&project)
        );
        let log = std::fs::read_to_string(project.join("gh.log")).unwrap();
        assert!(log.contains("label create factory "), "{log}");
        assert!(!log.contains("issue create"), "{log}");
        assert!(!log.contains("repo create"), "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn a_connect_that_fails_is_the_cores_error_and_adds_nothing() {
        crate::tests::fake_gh();
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        std::fs::create_dir_all(&folder).unwrap();
        let project = made(&home, &folder);
        std::fs::write(project.join("gh-down"), "").unwrap();
        let failed = connect_in(&home, &project.display().to_string(), "acme/app");
        let error = failed["error"].as_str().unwrap_or_default();
        assert!(error.contains("HTTP 502"), "{failed}");
        assert!(failed.get("connected").is_none(), "{failed}");
        assert!(paja::jono::known_checkouts(&home, "acme/app")
            .unwrap()
            .is_empty());
        // An empty field, and a folder that is not a full path, are refused before anything runs.
        let refused = connect_in(&home, &project.display().to_string(), " ");
        assert!(refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("GitHub repository"));
        let relative = connect_in(&home, "src/app", "acme/app");
        assert!(relative["error"]
            .as_str()
            .unwrap_or_default()
            .contains("not a full path"));
    }
}
