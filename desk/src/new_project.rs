//! Paja Desk's New project: `paja init --recommend` and `paja init --new` for a person with no
//! terminal, the checks the form makes before either runs, and a spec read from a file for the
//! project's first issue. Each function returns the JSON the window shows; the rules are the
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
/// empty one needs). `target` is `<folder>/<name>`, where the clone goes, once both are given;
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
        if let Err(err) = paja::init::check_stack(stack) {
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

/// The folder the clone goes in: a full path that, when it exists, is a folder, and in which
/// `target` is free for the clone.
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
    let events = home.events().read_all().ok()?;
    let newest = events
        .iter()
        .rev()
        .filter(|e| e.kind == paja::jono::EV_CHECKOUT)
        .find_map(|e| e.data["path"].as_str())?;
    Path::new(newest).parent().map(Path::to_path_buf)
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
    pub public: bool,
    /// The folder the clone goes in, as `<folder>/<name>`.
    pub folder: &'a str,
}

/// Create the project as `paja init --new` does, handing `on_line` each progress line, then add
/// its clone as Repositories' Add does. Returns `{project, added, add_error}`: `project` the
/// report `paja --json init --new` prints, `added` the sync's report, or `add_error` why the
/// clone couldn't be added. A form the core would refuse is refused before anything runs. A
/// failure is `{error, created, clone}`: once the repository was created, `created` names it and
/// its clone (`gh repo delete` is the core's error's to say), and `clone` says whether the clone
/// is there to add anyway.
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
        private: !form.public,
        dir: Some(folder.join(form.name.trim())),
    };
    let created = paja::mestari::listening(on_line, || paja::init::run_new(home, &folder, options));
    match created {
        Ok(report) => {
            let added = crate::repo_add_in(home, Path::new(&report.directory));
            let add_error = added.get("error").cloned().unwrap_or(Value::Null);
            json!({
                "project": report,
                "added": if add_error.is_null() { added } else { Value::Null },
                "add_error": add_error,
            })
        }
        Err(err) => {
            let created = err.downcast_ref::<paja::init::PartlyCreated>().cloned();
            let clone = created
                .as_ref()
                .is_some_and(|c| c.directory.join(".git").exists());
            json!({ "error": format!("{err:#}"), "created": created, "clone": clone })
        }
    }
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
            core(paja::init::check_stack("c$").unwrap_err())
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
                public: false,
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

    /// A bare repository the fake `gh repo clone` clones for `<folder>/<name>`, with `main` as
    /// its default branch; `seed` files are committed in it first.
    #[cfg(unix)]
    fn origin(folder: &Path, name: &str, seed: &[&str]) {
        std::fs::create_dir_all(folder).unwrap();
        let bare = folder.join(format!("{name}.git"));
        git(
            folder,
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        if seed.is_empty() {
            return;
        }
        let work = folder.join(format!("{name}-seed"));
        git(
            folder,
            &[
                "clone",
                "-q",
                bare.to_str().unwrap(),
                work.to_str().unwrap(),
            ],
        );
        for file in seed {
            std::fs::write(work.join(file), "").unwrap();
        }
        git(&work, &["add", "-A"]);
        git(
            &work,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-q",
                "-m",
                "seed",
            ],
        );
        git(&work, &["push", "-q", "origin", "HEAD:main"]);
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
                public: false,
                folder: &folder.display().to_string(),
            },
            move |line| into.lock().unwrap().push(line.to_string()),
        );
        let heard = heard.lock().unwrap().clone();
        (created, heard)
    }

    #[cfg(unix)]
    #[test]
    fn a_new_project_is_created_with_its_progress_added_and_takes_a_first_issue() {
        crate::tests::fake_gh();
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let folder = dir.path().join("src");
        origin(&folder, "app", &[]);
        let (created, heard) = create(&home, &folder);
        let clone = folder.join("app");
        assert_eq!(created["project"]["repo"], "acme/app", "{created}");
        assert_eq!(created["project"]["directory"], clone.display().to_string());
        assert_eq!(created["project"]["skeleton"], "built-in");
        assert_eq!(created["add_error"], Value::Null, "{created}");
        assert_eq!(created["added"]["repo"], "acme/app", "{created}");
        // The window heard each stage, as `paja init --new` writes them on stderr.
        assert_eq!(
            heard.first().map(String::as_str),
            Some("init: creating the repository app on GitHub")
        );
        assert_eq!(
            heard.last().map(String::as_str),
            Some("init: pushing the first commit to main")
        );
        // Added as Repositories' Add adds a checkout: Desk knows where acme/app is now.
        assert_eq!(
            paja::jono::known_checkouts(&home, "acme/app").unwrap(),
            std::slice::from_ref(&clone)
        );
        let filed = crate::work_file_in(&home, "acme/app", "Add search", "Goal: ...", dir.path());
        assert_eq!(
            filed["url"], "https://github.com/acme/app/issues/9",
            "{filed}"
        );
        let log = std::fs::read_to_string(clone.join("gh.log")).unwrap();
        assert!(
            log.contains("issue create --label paja --title Add search"),
            "{log}"
        );
        let created_log = std::fs::read_to_string(folder.join("gh.log")).unwrap();
        assert!(
            created_log.contains("repo create app --private"),
            "{created_log}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failure_after_the_repository_was_created_names_it_and_its_clone() {
        crate::tests::fake_gh();
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        // No bare repository to clone: the clone fails after `gh repo create`.
        let folder = dir.path().join("src");
        std::fs::create_dir_all(&folder).unwrap();
        let (failed, _) = create(&home, &folder);
        let error = failed["error"].as_str().unwrap_or_default();
        assert!(error.contains("gh repo delete acme/app"), "{failed}");
        assert_eq!(failed["created"]["repo"], "acme/app", "{failed}");
        assert_eq!(failed["clone"], false, "{failed}");

        // The clone holds `gh-down`, so creating the labels fails with the clone in place, which
        // Repositories' Add can add anyway.
        let folder = dir.path().join("other");
        origin(&folder, "app", &["gh-down"]);
        let (failed, _) = create(&home, &folder);
        let clone = folder.join("app");
        assert_eq!(failed["created"]["directory"], json!(clone), "{failed}");
        assert_eq!(failed["clone"], true, "{failed}");
        assert!(
            failed["error"]
                .as_str()
                .unwrap_or_default()
                .contains("creating the label"),
            "{failed}"
        );

        // `gh` itself failing before anything was created names nothing.
        let folder = dir.path().join("down");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("gh-down"), "").unwrap();
        let (failed, _) = create(&home, &folder);
        assert!(
            failed["error"]
                .as_str()
                .unwrap_or_default()
                .contains("HTTP 502"),
            "{failed}"
        );
        assert_eq!(failed["created"], Value::Null, "{failed}");
    }
}
