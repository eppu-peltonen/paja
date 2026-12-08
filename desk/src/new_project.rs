//! Paja Desk's New project: `paja init --recommend`, `paja init --new` and `paja init --connect`
//! for a person with no terminal, the checks the form makes before any runs, and a spec read from
//! a file for the project's first issue. Each function returns the JSON the window shows; the rules are the
//! core's (`paja::init`), and the window's `view.js` decides what to show from them.

use std::path::{Path, PathBuf};

use paja::home::Home;
use serde_json::{json, Map, Value};

/// The event that carries each progress line of a project being created to the window.
pub const PROGRESS: &str = "paja://init-progress";

/// The largest spec file [`read_spec_in`] reads.
const SPEC_MOST_BYTES: u64 = 1024 * 1024;

/// What the core would refuse in the New project form, before anything runs:
/// `{suggested_folder, target, skeleton, errors}`; `skeleton` is the kind a typed stack gets
/// (`built-in` or `generated`, null with none typed). `errors` maps `name`, `folder` and `stack` to the core's
/// words for each value it refuses; a field left empty is not judged (the window says what an
/// empty one needs). `target` is `<folder>/<name>`, where the project goes, once both are given;
/// `suggested_folder` the folder of the newest checkout Paja remembers, null when there is none.
pub fn check_in(home: &Home, name: &str, folder: &str, stack: &str) -> Value {
    let (name, folder, stack) = (name.trim(), folder.trim(), stack.trim());
    let mut errors = Map::new();
    let mut refuse = |field: &str, err: anyhow::Error| {
        errors.insert(field.to_string(), json!(format!("{err:#}")));
    };
    if !name.is_empty() {
        if let Err(err) = paja::init::check_name(name) {
            refuse("name", err);
        }
    }
    if !stack.is_empty() {
        if let Err(err) = paja::init::check_stacks(stack) {
            refuse("stack", err);
        }
    }
    let target = (!name.is_empty() && !folder.is_empty()).then(|| Path::new(folder).join(name));
    if !folder.is_empty() {
        if let Err(err) = check_folder(Path::new(folder), target.as_deref()) {
            refuse("folder", err);
        }
    }
    let skeleton = (!stack.is_empty()).then(|| paja::init::skeleton_of(stack));
    json!({
        "suggested_folder": suggested_folder(home),
        "target": target,
        "skeleton": skeleton,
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

/// The folder of the newest checkout Paja remembers (`paja work sync` records it), where a new
/// project likely goes too.
fn suggested_folder(home: &Home) -> Option<PathBuf> {
    let newest = paja::jono::newest_checkout(home).ok()??;
    newest.parent().map(Path::to_path_buf)
}

/// Stacks for what the person is `building`, with their `prefer`ences as typed (split on
/// commas), as `paja --json init --recommend` prints them.
pub fn recommend_in(home: &Home, building: &str, prefer: &str) -> Value {
    let prefer = paja::init::split_preferences(prefer);
    paja::init::recommend(home, building, &prefer)
        .and_then(|found| Ok(serde_json::to_value(found)?))
        .unwrap_or_else(crate::error)
}

/// What New project asks `paja init --new` for.
pub struct NewProject<'a> {
    pub name: &'a str,
    pub stack: &'a str,
    /// The folder the project goes in, as `<folder>/<name>`.
    pub folder: &'a str,
}

/// Create the project as `paja init --new` does, handing `on_line` each progress line: a local
/// git project, with nothing on GitHub, so Repositories can't add it until it is connected
/// ([`connect_in`]). Returns `{project}`, the report `paja --json init --new` prints, or
/// `{error}`; a form the core would refuse is refused before anything runs.
pub fn create_in(home: &Home, form: &NewProject, on_line: impl Fn(&str) + 'static) -> Value {
    let checked = check_in(home, form.name, form.folder, form.stack);
    let required = [
        ("name", form.name),
        ("folder", form.folder),
        ("stack", form.stack),
    ];
    if let Some((field, _)) = required.iter().find(|(_, v)| v.trim().is_empty()) {
        return json!({ "error": format!("New project needs a {field}; fill it in, then create the project") });
    }
    if let Some(refused) = checked["errors"]
        .as_object()
        .and_then(|e| e.values().next())
    {
        return json!({ "error": refused });
    }
    let folder = PathBuf::from(form.folder.trim());
    let options = paja::init::NewOptions {
        name: form.name.trim().to_string(),
        stack: form.stack.trim().to_string(),
        dir: Some(folder.join(form.name.trim())),
    };
    match paja::mestari::listening(on_line, || paja::init::run_new(home, &folder, options)) {
        Ok(report) => json!({ "project": report }),
        Err(err) => json!({ "error": format!("{err:#}") }),
    }
}

/// Connect the local project at `path` to the GitHub repository the person created for it
/// (`owner/name` or its URL), as `paja init --connect` does, then add it as Repositories' Add
/// does. Returns `{connected, added, add_error}`: `connected` the report `paja --json init
/// --connect` prints, `added` the sync's report, or `add_error` why the project couldn't be
/// added; or `{error}` when it wasn't connected.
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

/// The text of the Markdown spec at `path`, for the project's first issue: `{"text": ...}`.
pub fn read_spec_in(path: &str) -> Value {
    read_spec(Path::new(path.trim()))
        .map(|text| json!({ "text": text }))
        .unwrap_or_else(crate::error)
}

fn read_spec(path: &Path) -> anyhow::Result<String> {
    use anyhow::Context;
    let markdown = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    if !markdown {
        anyhow::bail!(
            "{} is not a Markdown file; give the full path of a `.md` file",
            path.display()
        );
    }
    let size = std::fs::metadata(path)
        .with_context(|| format!("reading {}; check the path", path.display()))?
        .len();
    if size > SPEC_MOST_BYTES {
        anyhow::bail!(
            "{} is {size} bytes, more than Desk reads for a spec (1 MiB); paste the part you \
             want instead",
            path.display()
        );
    }
    std::fs::read_to_string(path)
        .with_context(|| format!("reading {} as UTF-8 text", path.display()))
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

    #[test]
    fn the_form_is_refused_in_the_cores_words_before_anything_runs() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        let shown = folder.display().to_string();
        let fine = check_in(&home, "app", &shown, "rust");
        assert_eq!(fine["errors"], json!({}), "{fine}");
        assert_eq!(fine["skeleton"], "built-in", "{fine}");
        assert_eq!(check_in(&home, "", "", "Go")["skeleton"], "generated");
        // Several stacks, separated by commas as the preferences are, are one generated skeleton.
        let both = check_in(&home, "", "", "go, typescript");
        assert_eq!(both["errors"], json!({}), "{both}");
        assert_eq!(both["skeleton"], "generated", "{both}");
        let gap = check_in(&home, "", "", "go,,ts");
        assert_eq!(
            gap["errors"]["stack"],
            json!(format!(
                "{:#}",
                paja::init::check_stacks("go,,ts").unwrap_err()
            ))
        );
        assert_eq!(fine["target"], json!(folder.join("app")), "{fine}");
        assert_eq!(fine["suggested_folder"], Value::Null, "{fine}");

        let bad = check_in(&home, "my app", "src", "c$");
        let core = |err: anyhow::Error| json!(format!("{err:#}"));
        assert_eq!(
            bad["errors"]["name"],
            core(paja::init::check_name("my app").unwrap_err())
        );
        assert_eq!(
            bad["errors"]["stack"],
            core(paja::init::check_stacks("c$").unwrap_err())
        );
        let relative = bad["errors"]["folder"].as_str().unwrap_or_default();
        assert!(relative.contains("not a full path"), "{bad}");

        // A clone folder that already holds something is the folder's error, as the core says it.
        std::fs::create_dir_all(folder.join("app")).unwrap();
        std::fs::write(folder.join("app").join("README.md"), "mine").unwrap();
        let taken = check_in(&home, "app", &shown, "");
        let target = paja::init::check_target(&folder.join("app")).unwrap_err();
        assert_eq!(taken["errors"]["folder"], core(target), "{taken}");
        // An empty field is the window's to judge.
        assert_eq!(check_in(&home, "", "", "")["errors"], json!({}));
        // Nothing ran: no gh, no event.
        assert!(home.events().read_all().unwrap().is_empty());
        let refused = create_in(
            &home,
            &NewProject {
                name: "my app",
                stack: "rust",
                folder: &shown,
            },
            |_| {},
        );
        assert_eq!(
            refused,
            json!({ "error": core(paja::init::check_name("my app").unwrap_err()) })
        );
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

    #[test]
    fn a_recommendation_with_nothing_to_go_on_is_the_cores_error() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let core = paja::init::recommend(&home, " ", &[]).unwrap_err();
        assert_eq!(
            recommend_in(&home, " ", "rust, axum"),
            json!({ "error": format!("{core:#}") })
        );
    }

    #[test]
    fn a_spec_is_read_from_a_markdown_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let spec = dir.path().join("spec.MD");
        std::fs::write(&spec, "# Add search\n\nGoal: find things.\n").unwrap();
        let read = read_spec_in(&format!(" {} ", spec.display()));
        assert_eq!(read["text"], "# Add search\n\nGoal: find things.\n");
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "x").unwrap();
        let refused = read_spec_in(&notes.display().to_string());
        let error = refused["error"].as_str().unwrap_or_default();
        assert!(error.contains("not a Markdown file"), "{refused}");
        let missing = read_spec_in(&dir.path().join("gone.md").display().to_string());
        let error = missing["error"].as_str().unwrap_or_default();
        assert!(error.contains("check the path"), "{missing}");
    }

    #[cfg(unix)]
    fn create(home: &Home, folder: &Path) -> (Value, Vec<String>) {
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = heard.clone();
        let created = create_in(
            home,
            &NewProject {
                name: "app",
                stack: "rust",
                folder: &folder.display().to_string(),
            },
            move |line| into.lock().unwrap().push(line.to_string()),
        );
        let heard = heard.lock().unwrap().clone();
        (created, heard)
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
    fn a_new_project_is_made_locally_then_connected_added_and_takes_a_first_issue() {
        crate::tests::fake_gh();
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        std::fs::create_dir_all(&folder).unwrap();
        let (created, heard) = create(&home, &folder);
        let project = folder.join("app");
        assert_eq!(
            created["project"]["directory"],
            project.display().to_string(),
            "{created}"
        );
        assert_eq!(created["project"]["skeleton"], "built-in");
        assert!(created["project"].get("repo").is_none(), "{created}");
        // The window heard each stage, as `paja init --new` writes them on stderr, and nothing
        // asked GitHub.
        assert_eq!(
            heard.first().map(String::as_str),
            Some(format!("init: making {} a git repository", project.display()).as_str())
        );
        assert_eq!(
            heard.last().map(String::as_str),
            Some("init: committing the skeleton on main")
        );
        assert!(!project.join("gh.log").exists() && !folder.join("gh.log").exists());

        // Connected to the repository the person made, it is added as Repositories' Add adds a
        // checkout: Desk knows where acme/app is now.
        let bare = github_repository(&folder, &project);
        let connected = connect_in(&home, &format!(" {} ", project.display()), " acme/app ");
        assert_eq!(connected["connected"]["repo"], "acme/app", "{connected}");
        assert_eq!(connected["connected"]["pushed"], true, "{connected}");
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
        let filed = crate::work_file_in(&home, "acme/app", "Add search", "Goal: ...", dir.path());
        assert_eq!(
            filed["url"], "https://github.com/acme/app/issues/9",
            "{filed}"
        );
        let log = std::fs::read_to_string(project.join("gh.log")).unwrap();
        assert!(log.contains("label create paja "), "{log}");
        assert!(
            log.contains("issue create --label paja --title Add search"),
            "{log}"
        );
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
        let (created, _) = create(&home, &folder);
        assert!(created.get("error").is_none(), "{created}");
        let project = folder.join("app");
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
        // A project folder already there is refused before anything is written.
        let (again, _) = create(&home, &folder);
        let error = again["error"].as_str().unwrap_or_default();
        assert!(error.contains("is not empty"), "{again}");
    }
}
