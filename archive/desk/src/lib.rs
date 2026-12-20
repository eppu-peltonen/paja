//! Paja Desk: a desktop window over Paja's core. It is a fourth door to the same core as the
//! CLI, the MCP server and the plugin: its commands call the library functions the CLI calls
//! and return the JSON `paja --json` prints. It keeps no state of its own; everything comes from
//! replaying `$PAJA_HOME`'s event log.

// Tests start programs directly; Desk makes them with `platform::command` (clippy.toml).
#![cfg_attr(test, allow(clippy::disallowed_methods))]
// The function budgets (Cargo.toml, clippy.toml) hold Desk's code, not its tests.
#![cfg_attr(test, allow(clippy::too_many_lines, clippy::cognitive_complexity))]

use std::path::{Path, PathBuf};
use std::time::Duration;

use paja::home::Home;
use paja::jono;
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

pub mod huolto;
pub mod new_project;
pub mod runs;
use runs::Launcher;

/// The event the window hears when it asked to close while Desk's runs are going, with their
/// repositories, so the person decides whether to stop them or leave them running.
pub const CLOSE_ASKED: &str = "paja://close-asked";

/// The event the window hears when Paja's event log changed, so it reads the queue again.
pub const CHANGED: &str = "paja://events-changed";

/// Every repository's work items, as `paja --json work list --all` prints them. An error is
/// `{"error": "..."}` with the text the CLI prints.
#[tauri::command]
async fn work_list() -> Value {
    off_main(|home| work_list_in(home, &checkout())).await
}

/// [`work_list`] for `home`. `checkout` is only asked for its repository when the log still
/// holds events from before items carried one.
pub fn work_list_in(home: &Home, checkout: &Path) -> Value {
    match list_items(home, checkout).and_then(|items| Ok(serde_json::to_value(items)?)) {
        Ok(items) => items,
        Err(err) => error(err),
    }
}

/// [`jono::list_all_from`] in `cwd`; when that fails (Desk started from a shortcut, so `cwd` is
/// `/` or `System32` and a log from before items carried a repository can't ask `gh` there), in
/// each checkout Paja remembers, and the first error when none of them helps.
fn list_items(home: &Home, cwd: &Path) -> anyhow::Result<Vec<jono::WorkItem>> {
    let first = match jono::list_all_from(home, cwd) {
        Ok(items) => return Ok(items),
        Err(err) => err,
    };
    // Only a log with items from before they carried a repository, and no `work.*` event naming
    // one, asks `gh` in the directory, and such a log has no `work.checkout` event: the folders
    // Paja made environments from (`env.created`) are the checkouts it has. A log that can't be
    // read fails the same way in every directory, so reading it again for them is harmless: the
    // first error is the one returned, whatever goes wrong below.
    let events = home.events().read_all().unwrap_or_default();
    let mut tried: Vec<PathBuf> = Vec::new();
    for event in events.iter().rev() {
        if event.kind != paja::ahjo::EV_CREATED {
            continue;
        }
        let Some(path) = event.data["repo"].as_str().map(PathBuf::from) else {
            continue;
        };
        if tried.contains(&path) || !path.is_dir() {
            continue;
        }
        // Each try is a `gh repo view`, and the window refreshes often: ask about only the
        // newest few, as `checkout_of` does.
        if tried.len() >= CHECKOUTS_ASKED {
            break;
        }
        if let Ok(items) = jono::list_all_from(home, &path) {
            return Ok(items);
        }
        tried.push(path);
    }
    Err(first)
}

/// Where an item's latest run is, for the run view: [`paja::mestari::live::live`], or null when
/// no run has started it.
#[tauri::command]
async fn work_run(repo: String, number: u64) -> Value {
    off_main(move |home| work_run_in(home, &repo, number)).await
}

pub fn work_run_in(home: &Home, repo: &str, number: u64) -> Value {
    match paja::mestari::live::live(home, repo, number)
        .and_then(|live| Ok(serde_json::to_value(live)?))
    {
        Ok(live) => live,
        Err(err) => error(err),
    }
}

/// Item `number`'s run record, as `paja --json work record` prints it: the record's fields,
/// `markdown`, and `published`, the Markdown as Paja publishes it on the pull request or issue,
/// which the item view shows read-only. It reads the log only and asks `gh` nothing.
#[tauri::command]
async fn work_record(repo: String, number: u64) -> Value {
    off_main(move |home| work_record_in(home, &repo, number, &checkout())).await
}

/// [`work_record`] for `home`. The newest checkout Paja remembers for `repo` (else `cwd`) is the
/// path the published text names `<repository>`.
pub fn work_record_in(home: &Home, repo: &str, number: u64, cwd: &Path) -> Value {
    let checkout = jono::known_checkouts(home, repo)
        .ok()
        .and_then(|paths| paths.into_iter().next())
        .unwrap_or_else(|| cwd.to_path_buf());
    paja::mestari::publish::shown(home, &checkout, repo, number).unwrap_or_else(error)
}

/// Answer escalated item `number` of `repo`, as `paja --json work answer` does: it records the
/// answer, queues the item again and posts the answer on the issue. Returns the item's JSON.
#[tauri::command]
async fn work_answer(repo: String, number: u64, text: String) -> Value {
    off_main(move |home| work_answer_in(home, &repo, number, &text, &checkout())).await
}

/// [`work_answer`] for `home`.
pub fn work_answer_in(home: &Home, repo: &str, number: u64, text: &str, cwd: &Path) -> Value {
    let answered = checkout_of(home, repo, cwd)
        .and_then(|path| jono::answer(home, &path, number, text))
        .and_then(|item| Ok(serde_json::to_value(item)?));
    answered.unwrap_or_else(error)
}

/// Talk escalated item `number` of `repo` through with Mestari, as `paja --json work discuss`
/// does: one short read-only agent call that replies, and turns a direction into an answer for
/// the person to confirm. Returns `{repo, number, said, reply, answer, cost_usd}`.
#[tauri::command]
async fn work_discuss(repo: String, number: u64, text: String) -> Value {
    off_main(move |home| work_discuss_in(home, &repo, number, &text, &checkout())).await
}

/// [`work_discuss`] for `home`.
pub fn work_discuss_in(home: &Home, repo: &str, number: u64, text: &str, cwd: &Path) -> Value {
    let talked = checkout_of(home, repo, cwd)
        .and_then(|path| paja::mestari::discuss(home, &path, number, text))
        .and_then(|talk| Ok(serde_json::to_value(talk)?));
    talked.unwrap_or_else(error)
}

/// Draft a spec issue for `repo` from the person's few words, as `paja --json work draft`
/// does. Returns `{repo, said, title, body, cost_usd}`; nothing is filed.
#[tauri::command]
async fn work_draft(repo: String, text: String) -> Value {
    off_main(move |home| work_draft_in(home, &repo, &text, &checkout())).await
}

/// [`work_draft`] for `home`.
pub fn work_draft_in(home: &Home, repo: &str, text: &str, cwd: &Path) -> Value {
    let drafted = checkout_of(home, repo, cwd)
        .and_then(|path| paja::mestari::draft(home, &path, text))
        .and_then(|draft| Ok(serde_json::to_value(draft)?));
    drafted.unwrap_or_else(error)
}

/// File a new issue with `repo`'s work label, as `paja --json work file` does. Returns
/// `{"url": ...}`.
#[tauri::command]
async fn work_file(repo: String, title: String, body: String) -> Value {
    off_main(move |home| work_file_in(home, &repo, &title, &body, &checkout())).await
}

/// Run a core call on a blocking thread, so replaying a long log or waiting for `gh` never
/// freezes the window.
async fn off_main(call: impl FnOnce(&Home) -> Value + Send + 'static) -> Value {
    let ran = tauri::async_runtime::spawn_blocking(move || match Home::from_env() {
        Ok(home) => call(&home),
        Err(err) => error(err),
    })
    .await;
    ran.unwrap_or_else(|err| json!({ "error": format!("Paja's worker stopped: {err}") }))
}

/// [`work_file`] for `home`.
pub fn work_file_in(home: &Home, repo: &str, title: &str, body: &str, cwd: &Path) -> Value {
    let filed = checkout_of(home, repo, cwd)
        .and_then(|path| jono::file(home, &path, title, body))
        .and_then(|filed| Ok(serde_json::to_value(filed)?));
    filed.unwrap_or_else(error)
}

/// How many remembered checkouts [`checkout_of`] asks `gh` about, newest first, before it
/// gives up on them: each question is a `gh repo view`.
const CHECKOUTS_ASKED: usize = 3;

/// Where to run the core's commands for `repo`: the newest checkout Paja worked in for it that
/// is still a checkout of `repo`, else the directory Desk started in when that is one.
pub(crate) fn checkout_of(home: &Home, repo: &str, cwd: &Path) -> anyhow::Result<PathBuf> {
    checkout_within(home, repo, cwd, CHECKOUTS_ASKED)
}

/// [`checkout_of`], asking about at most `asked` remembered checkouts.
fn checkout_within(home: &Home, repo: &str, cwd: &Path, asked: usize) -> anyhow::Result<PathBuf> {
    // The core asks `gh` which repository a checkout is, so a checkout whose remote has since
    // changed would act on another repository's item: it must still be `repo`.
    for path in jono::known_checkouts(home, repo)?.into_iter().take(asked) {
        // A failing `gh` is its own error, not a reason to look elsewhere.
        if jono::repo_name(home, &path)?.eq_ignore_ascii_case(repo) {
            return Ok(path);
        }
    }
    if jono::repo_name(home, cwd).is_ok_and(|name| name.eq_ignore_ascii_case(repo)) {
        return Ok(cwd.to_path_buf());
    }
    anyhow::bail!(
        "Paja doesn't know where {repo} is checked out yet: add it with its checkout folder \
         under Repositories (or run `paja work sync` there), or start Paja from inside it"
    )
}

/// How long `gh` may take to say which repository a checkout is, when the list asks.
const LIST_LOOKUP_LIMIT: Duration = Duration::from_secs(10);

/// How long the list reuses `gh`'s answer for a repository: the window refreshes every few
/// seconds, and each fresh answer is a `gh repo view` that shares GitHub's rate limit with runs.
const LIST_LOOKUP_TTL: Duration = Duration::from_secs(30);

type Memo = std::collections::HashMap<
    String,
    (
        std::time::Instant,
        Vec<PathBuf>,
        (Option<PathBuf>, Option<String>),
    ),
>;

/// The checkout the repository list shows for `repo`, and why `gh` couldn't settle it: the same
/// lookup as [`checkout_of`] (newest still-matching checkout, else `cwd`), but a failing or
/// slow `gh` keeps the newest remembered checkout listed, with the error, rather than
/// reporting no checkout. A memo of the last answer, kept for [`LIST_LOOKUP_TTL`], is not a
/// store: the event log and `gh` stay the truth.
fn listed_checkout(home: &Home, repo: &str, cwd: &Path) -> (Option<PathBuf>, Option<String>) {
    static MEMO: std::sync::OnceLock<std::sync::Mutex<Memo>> = std::sync::OnceLock::new();
    let known = match jono::known_checkouts(home, repo) {
        Ok(known) => known,
        Err(err) => return (None, Some(format!("{err:#}"))),
    };
    let key = format!("{}\n{repo}\n{}", home.root().display(), cwd.display());
    let memo = MEMO.get_or_init(Default::default);
    // A new or changed remembered checkout makes the answer stale at once.
    if let Some((at, remembered, answer)) = memo.lock().ok().and_then(|m| m.get(&key).cloned()) {
        if at.elapsed() < LIST_LOOKUP_TTL && remembered == known {
            return answer;
        }
    }
    let answer = lookup_listed_checkout(home, repo, cwd, &known);
    if let Ok(mut m) = memo.lock() {
        m.insert(key, (std::time::Instant::now(), known, answer.clone()));
    }
    answer
}

fn lookup_listed_checkout(
    home: &Home,
    repo: &str,
    cwd: &Path,
    known: &[PathBuf],
) -> (Option<PathBuf>, Option<String>) {
    let matches = |path: &Path| {
        jono::repo_name_within(home, path, Some(LIST_LOOKUP_LIMIT))
            .map(|name| name.eq_ignore_ascii_case(repo))
    };
    for path in known.iter().take(CHECKOUTS_ASKED) {
        match matches(path) {
            Ok(true) => return (Some(path.clone()), None),
            Ok(false) => {}
            // `gh` failed, so nothing says the newest checkout is wrong: keep it.
            Err(err) => return (known.first().cloned(), Some(format!("{err:#}"))),
        }
    }
    match matches(cwd) {
        Ok(true) => (Some(cwd.to_path_buf()), None),
        _ => (None, None),
    }
}

/// The repositories Paja knows: every one with a work item or a remembered checkout, with the
/// checkout Desk would use (null when it doesn't know one) and where its runs stand
/// ([`Launcher::status`]).
#[tauri::command]
async fn repos(launcher: tauri::State<'_, Launcher>) -> Result<Value, String> {
    let launcher = launcher.inner().clone();
    Ok(off_main(move |home| repos_in(home, &launcher, &checkout())).await)
}

/// [`repos`] for `home`.
pub fn repos_in(home: &Home, launcher: &Launcher, cwd: &Path) -> Value {
    let listed = (|| -> anyhow::Result<Value> {
        let mut names: Vec<String> = list_items(home, cwd)?
            .into_iter()
            .map(|item| item.repo)
            .filter(|repo| !repo.is_empty())
            .collect();
        let events = home.events().read_all()?;
        names.extend(
            events
                .iter()
                .filter(|e| e.kind == jono::EV_CHECKOUT)
                .filter_map(|e| e.data["repo"].as_str().map(str::to_string)),
        );
        // A repository the person removed stays off the list until a sync names it again.
        let removed = jono::removed(&events);
        names.retain(|name| !removed.contains(&name.to_ascii_lowercase()));
        names.sort();
        names.dedup();
        let repos: Vec<Value> = names
            .iter()
            .map(|repo| {
                let (checkout, checkout_error) = listed_checkout(home, repo, cwd);
                json!({
                    "repo": repo,
                    "checkout": checkout,
                    "checkout_error": checkout_error,
                    "runs": launcher.status(home, repo),
                })
            })
            .collect();
        Ok(Value::Array(repos))
    })();
    listed.unwrap_or_else(error)
}

/// Take a repository off Desk's list and the board, as `paja repo remove` does: [`repo_remove_in`].
#[tauri::command]
async fn repo_remove(repo: String) -> Value {
    off_main(move |home| repo_remove_in(home, repo.trim())).await
}

/// [`repo_remove`] for `home`: `{repo, removed: true}`, the JSON `paja --json repo remove` prints.
pub fn repo_remove_in(home: &Home, repo: &str) -> Value {
    jono::remove(home, repo)
        .and_then(|removed| Ok(serde_json::to_value(removed)?))
        .unwrap_or_else(error)
}

/// Add a repository by its checkout folder: sync its issues there, as `paja work sync` does,
/// which also remembers the checkout. Returns the sync's JSON.
#[tauri::command]
async fn repo_add(path: String) -> Value {
    off_main(move |home| repo_add_in(home, Path::new(path.trim()))).await
}

/// [`repo_add`] for `home`; Connect adds the project it connected with it too.
pub fn repo_add_in(home: &Home, path: &Path) -> Value {
    paja::mestari::sync(home, path)
        .and_then(|report| Ok(serde_json::to_value(report)?))
        .unwrap_or_else(error)
}

/// What New project's Start step would be refused for before anything runs, and the folder it
/// suggests: [`new_project::check_in`].
#[tauri::command]
async fn new_project_check(name: String, folder: String, spec: String) -> Value {
    off_main(move |home| new_project::check_in(home, &name, &folder, &spec)).await
}

/// The interview New project reopens at, from the log: [`new_project::open_in`].
#[tauri::command]
async fn new_project_open() -> Value {
    off_main(new_project::open_in).await
}

/// The projects New project made that aren't connected to GitHub yet:
/// [`new_project::unconnected_in`].
#[tauri::command]
async fn projects_unconnected() -> Value {
    off_main(new_project::unconnected_in).await
}

/// Each progress line a New project call writes, sent to the window as
/// [`new_project::PROGRESS`].
fn progress_to(app: tauri::AppHandle) -> impl Fn(&str) + 'static {
    move |line| {
        let _ = app.emit(new_project::PROGRESS, line);
    }
}

/// Start Mestari's planning interview as `paja project start` does: [`new_project::start_in`].
#[tauri::command]
async fn new_project_start(
    app: tauri::AppHandle,
    name: String,
    folder: String,
    about: String,
    spec: String,
    prefer: String,
) -> Value {
    off_main(move |home| {
        let form = new_project::Start {
            name: &name,
            folder: &folder,
            about: &about,
            spec: &spec,
            prefer: &prefer,
        };
        new_project::start_in(home, &form, progress_to(app))
    })
    .await
}

/// Answer the interview's open round as `paja project answer` does:
/// [`new_project::answer_in`].
#[tauri::command]
async fn new_project_answer(app: tauri::AppHandle, name: String, answers: Value) -> Value {
    off_main(move |home| new_project::answer_in(home, &name, &answers, progress_to(app))).await
}

/// Make the planned project, or send the plan back with a note, as `paja project make` does:
/// [`new_project::make_in`].
#[tauri::command]
async fn new_project_make(app: tauri::AppHandle, name: String, note: Option<String>) -> Value {
    off_main(move |home| new_project::make_in(home, &name, note.as_deref(), progress_to(app))).await
}

/// Connect a local project to the GitHub repository the person created for it, as `paja init
/// --connect` does, and add it: [`new_project::connect_in`].
#[tauri::command]
async fn repo_connect(path: String, repository: String) -> Value {
    off_main(move |home| new_project::connect_in(home, &path, &repository)).await
}

/// `paja run --check` for `repo`'s checkout: each part's checks a run needs, each with its fix.
#[tauri::command]
async fn repo_check(repo: String) -> Value {
    off_main(move |home| {
        checkout_of(home, &repo, &checkout())
            .and_then(|path| paja::mestari::ready::check(home, &path))
            .and_then(|report| Ok(serde_json::to_value(report)?))
            .unwrap_or_else(error)
    })
    .await
}

/// Kaava for `repo`'s checkout, as `paja --json kaava` prints it: what every agent works from.
#[tauri::command]
async fn kaava(repo: String) -> Value {
    off_main(move |home| {
        checkout_of(home, &repo, &checkout())
            .and_then(|path| paja::kaava::summary_for(home, &path, Some(&repo)))
            .and_then(|kaava| Ok(serde_json::to_value(kaava)?))
            .unwrap_or_else(error)
    })
    .await
}

/// Huolto's record of `repo`, as `paja --json huolto status` prints it: [`huolto::status_in`].
#[tauri::command]
async fn huolto_status(repo: String) -> Value {
    off_main(move |home| huolto::status_in(home, &repo, &checkout())).await
}

/// Run `repo`'s Huolto axis `axis` now, as `paja --json huolto --axis` does: [`huolto::run_in`].
#[tauri::command]
async fn huolto_run(repo: String, axis: String) -> Value {
    off_main(move |home| huolto::run_in(home, &repo, &axis, &checkout())).await
}

/// Close `repo`'s open Huolto problem `id` with why, as `paja --json huolto close` does:
/// [`huolto::close_in`].
#[tauri::command]
async fn huolto_close(repo: String, id: String, note: String) -> Value {
    off_main(move |home| huolto::close_in(home, &repo, &id, &note, &checkout())).await
}

/// Start `paja run` for `repo`: one item, or `every` to keep going. Refused while a check of
/// `paja run --check` fails (the error lists the fixes) or a run of `repo` is going. A
/// repository Paja isn't set up for yet is set up by the run first (`setting_up` says so).
#[tauri::command]
async fn run_start(
    launcher: tauri::State<'_, Launcher>,
    repo: String,
    every: bool,
    workers: Option<u32>,
) -> Result<Value, String> {
    let launcher = launcher.inner().clone();
    Ok(
        off_main(move |home| run_start_in(home, &launcher, &repo, every, workers, &checkout()))
            .await,
    )
}

/// [`run_start`] for `home`. `workers` runs a factory of that many workers (`paja run
/// --every --workers`), with `every`.
pub fn run_start_in(
    home: &Home,
    launcher: &Launcher,
    repo: &str,
    every: bool,
    workers: Option<u32>,
    cwd: &Path,
) -> Value {
    let started = checkout_of(home, repo, cwd).and_then(|path| {
        let report = paja::mestari::ready::check(home, &path)?;
        if !report.ok {
            let failed: Vec<String> = report
                .checks
                .iter()
                .filter(|c| c.status == paja::mestari::ready::Status::Failed)
                .map(|c| {
                    let part = c.part.as_str();
                    match &c.fix {
                        Some(fix) => format!("{part} {}: {} ({fix})", c.name, c.detail),
                        None => format!("{part} {}: {}", c.name, c.detail),
                    }
                })
                .collect();
            anyhow::bail!(
                "the run check found what would stop a run of {repo}; fix it first:\n{}",
                failed.join("\n")
            );
        }
        let mut started = launcher.start(home, repo, &path, every, workers)?;
        // The run sets a repository Paja isn't set up for up first: the window says so.
        if let Some(fields) = started.as_object_mut() {
            fields.insert("setting_up".to_string(), Value::Bool(!report.set_up));
        }
        Ok(started)
    });
    started.unwrap_or_else(error)
}

/// The factory of `repo`, as `paja --json factory status` prints it.
#[tauri::command]
async fn pool_status(repo: String) -> Value {
    off_main(move |home| pool_status_in(home, &repo)).await
}

/// [`pool_status`] for `home`.
pub fn pool_status_in(home: &Home, repo: &str) -> Value {
    paja::mestari::pool::status(home, repo)
        .and_then(|status| Ok(serde_json::to_value(status)?))
        .unwrap_or_else(error)
}

/// The board of `repo`, as `paja --json factory board` prints it.
#[tauri::command]
async fn pool_board(repo: String) -> Value {
    off_main(move |home| pool_board_in(home, &repo)).await
}

/// [`pool_board`] for `home`.
pub fn pool_board_in(home: &Home, repo: &str) -> Value {
    paja::mestari::board::board(home, repo)
        .and_then(|board| Ok(serde_json::to_value(board)?))
        .unwrap_or_else(error)
}

/// Check the usage window now, as `paja --json factory check-usage` does: one tiny Claude Code
/// session, recorded, which releases a usage pause when the window is under its limit.
#[tauri::command]
async fn pool_check_usage(repo: String) -> Value {
    off_main(move |home| {
        checkout_of(home, &repo, &checkout())
            .and_then(|path| paja::mestari::pool::check_usage_now(home, &path))
            .and_then(|check| Ok(serde_json::to_value(check)?))
            .unwrap_or_else(error)
    })
    .await
}

/// Set the worker count of `repo`'s factory, as `paja --json factory workers <N>` does, or with
/// null show it. A running factory reads it on its next tick.
#[tauri::command]
async fn pool_workers(repo: String, workers: Option<u32>) -> Value {
    off_main(move |home| pool_workers_in(home, &repo, workers)).await
}

/// [`pool_workers`] for `home`.
pub fn pool_workers_in(home: &Home, repo: &str, workers: Option<u32>) -> Value {
    paja::mestari::pool::workers(home, repo, workers)
        .and_then(|workers| Ok(serde_json::to_value(workers)?))
        .unwrap_or_else(error)
}

/// The models chosen for `repo`'s roles (`owner/name`), as `paja --json settings models` prints
/// them.
#[tauri::command]
async fn models(repo: String) -> Value {
    off_main(move |home| models_in(home, &repo)).await
}

/// [`models`] for `home`.
pub fn models_in(home: &Home, repo: &str) -> Value {
    paja::settings::show_models(home, repo)
        .and_then(|report| Ok(serde_json::to_value(report)?))
        .unwrap_or_else(error)
}

/// Choose the model (and effort) `role` runs on in `repo`, or with no model put it back to the
/// repository's `.paja/models`, as `paja --json settings model` does; returns the repository's
/// choices.
#[tauri::command]
async fn models_set(
    repo: String,
    role: String,
    model: Option<String>,
    effort: Option<String>,
) -> Value {
    off_main(move |home| models_set_in(home, &repo, &role, model.as_deref(), effort.as_deref()))
        .await
}

/// [`models_set`] for `home`.
pub fn models_set_in(
    home: &Home,
    repo: &str,
    role: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Value {
    paja::settings::set_model(home, repo, role, model, effort)
        .and_then(|report| Ok(serde_json::to_value(report)?))
        .unwrap_or_else(error)
}

/// Paja's settings, as `paja --json settings` prints them.
#[tauri::command]
async fn settings() -> Value {
    off_main(settings_in).await
}

/// [`settings`] for `home`.
pub fn settings_in(home: &Home) -> Value {
    paja::settings::show(home)
        .and_then(|report| Ok(serde_json::to_value(report)?))
        .unwrap_or_else(error)
}

/// Set one of Paja's settings, or with null put it back to its default, as `paja --json
/// settings set` and `reset` do; returns every setting.
#[tauri::command]
async fn settings_set(key: String, value: Option<String>) -> Value {
    off_main(move |home| settings_set_in(home, &key, value.as_deref())).await
}

/// [`settings_set`] for `home`.
pub fn settings_set_in(home: &Home, key: &str, value: Option<&str>) -> Value {
    paja::settings::set(home, key, value)
        .and_then(|report| Ok(serde_json::to_value(report)?))
        .unwrap_or_else(error)
}

/// The event kinds the factory view's stream shows: the factory's own and its workers' runs'.
const STREAM_KINDS: [&str; 2] = ["pool.", "run."];

/// The latest `limit` events of `repo`'s factory and runs, newest first, as `paja --json log`
/// prints them, for the factory view's live stream.
#[tauri::command]
async fn pool_events(repo: String, limit: usize) -> Value {
    off_main(move |home| pool_events_in(home, &repo, limit)).await
}

/// [`pool_events`] for `home`.
pub fn pool_events_in(home: &Home, repo: &str, limit: usize) -> Value {
    let events = home.events().read_all().map(|events| {
        events
            .into_iter()
            .rev()
            .filter(|e| STREAM_KINDS.iter().any(|kind| e.kind.starts_with(kind)))
            .filter(|e| e.data["repo"] == repo)
            .take(limit)
            .collect::<Vec<_>>()
    });
    events
        .and_then(|events| Ok(serde_json::to_value(events)?))
        .unwrap_or_else(error)
}

/// Ask Desk's run of `repo` to stop after the step in flight, or `now`.
#[tauri::command]
async fn run_stop(
    launcher: tauri::State<'_, Launcher>,
    repo: String,
    now: bool,
) -> Result<Value, String> {
    let launcher = launcher.inner().clone();
    Ok(off_main(move |home| {
        launcher
            .stop(&repo, now)
            .map(|()| launcher.status(home, &repo))
            .unwrap_or_else(error)
    })
    .await)
}

/// Close Desk after the person chose what happens to its runs: `stop` sends each one `stop
/// now` and waits for them to end, ending a `paja` still going after the grace period, so none
/// is left stuck; otherwise they keep going on their own.
#[tauri::command]
async fn close_desk(
    app: tauri::AppHandle,
    launcher: tauri::State<'_, Launcher>,
    stop: bool,
) -> Result<(), String> {
    if stop {
        let launcher = launcher.inner().clone();
        tauri::async_runtime::spawn_blocking(move || launcher.stop_all_now(runs::STOP_NOW_GRACE))
            .await
            .map_err(|err| err.to_string())?;
    }
    app.exit(0);
    Ok(())
}

/// Desk's version and the `paja` it found: the one installed next to Desk (an installer puts
/// it there), else the one on `PATH`. `{"desk", "paja", "paja_path", "matches"}`; `paja` is
/// null when none answered `paja --json --version`.
#[tauri::command]
async fn about() -> Value {
    tauri::async_runtime::spawn_blocking(|| about_with(&paja_candidates()))
        .await
        .unwrap_or_else(|err| json!({ "error": format!("Paja's worker stopped: {err}") }))
}

/// The `paja` Desk starts runs with: the first of [`paja_candidates`] that exists, else the
/// name alone, found on `PATH`.
fn paja_program() -> PathBuf {
    let candidates = paja_candidates();
    candidates
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .unwrap_or_else(|| candidates.last().cloned().unwrap_or_else(|| "paja".into()))
}

/// Where the `paja` Desk runs is, as a path: [`paja_program`] when it names a file, else the
/// first match on `PATH`. None when there is none.
fn paja_found() -> Option<PathBuf> {
    paja_found_in(&paja_candidates(), std::env::var_os("PATH").as_deref())
}

/// [`paja_found`] with the candidates and `PATH` given: the first candidate that is a file,
/// else the last one (the bare name) looked up on `path`.
fn paja_found_in(candidates: &[PathBuf], path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if let Some(found) = candidates.iter().find(|p| p.is_file()) {
        return Some(found.clone());
    }
    let found = shown_path(candidates.last()?, path);
    found.is_file().then_some(found)
}

/// The `paja` programs Desk tries, in order.
fn paja_candidates() -> Vec<PathBuf> {
    let name = if cfg!(windows) { "paja.exe" } else { "paja" };
    let mut found = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        found.push(dir.join(name));
    }
    found.push(PathBuf::from(name));
    found
}

/// [`about`] with the `paja` programs to try.
pub fn about_with(candidates: &[PathBuf]) -> Value {
    let desk = env!("CARGO_PKG_VERSION");
    for program in candidates {
        let mut cmd = paja::platform::command(program);
        let Ok(out) = paja::platform::no_console(&mut cmd)
            .args(["--json", "--version"])
            .stdin(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        let Ok(reply) = serde_json::from_slice::<Value>(&out.stdout) else {
            continue;
        };
        if let Some(version) = reply["version"].as_str() {
            return json!({
                "desk": desk,
                "paja": version,
                "paja_commit": reply["commit"],
                "paja_path": shown_path(program, std::env::var_os("PATH").as_deref()).to_string_lossy(),
                "matches": version == desk,
            });
        }
    }
    json!({ "desk": desk, "paja": null, "paja_path": null, "matches": false })
}

/// Where `program` is: itself when it names a folder, else the first match in `path` (the
/// value of `PATH`), so the window shows which `paja` answered rather than its bare name.
fn shown_path(program: &Path, path: Option<&std::ffi::OsStr>) -> PathBuf {
    if program.components().count() != 1 {
        return program.to_path_buf();
    }
    path.into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
        .unwrap_or_else(|| program.to_path_buf())
}

/// The directory Desk was started in: the checkout, when started from one.
fn checkout() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub(crate) fn error(err: anyhow::Error) -> Value {
    json!({ "error": format!("{err:#}") })
}

/// A fingerprint of the event log that changes whenever an event is appended: its length and
/// modification time. None while the file doesn't exist.
fn fingerprint(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// Tell the window each time the event log changes. The log is append-only, so a poll of its
/// size and time is enough, and works the same on every platform. A home that can't be opened
/// yet (its folder can't be made, say) is tried again, so the window doesn't stop refreshing
/// for good.
fn watch(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let home = loop {
            match Home::from_env() {
                Ok(home) => break home,
                Err(_) => std::thread::sleep(Duration::from_secs(5)),
            }
        };
        let path = home.root().join("events.jsonl");
        // The window may have missed changes while the home couldn't be opened.
        let _ = app.emit(CHANGED, ());
        let mut seen = fingerprint(&path);
        loop {
            std::thread::sleep(Duration::from_millis(750));
            let now = fingerprint(&path);
            if now != seen {
                seen = now;
                let _ = app.emit(CHANGED, ());
            }
        }
    });
}

/// The window's size when it opens, in logical pixels (`desk/tauri.conf.json` holds the same).
const WINDOW_SIZE: (f64, f64) = (1440.0, 900.0);

/// The size to open at on a screen of `screen` logical pixels: [`WINDOW_SIZE`], or the screen's
/// own when it is smaller.
fn window_size_for(screen: (f64, f64)) -> (f64, f64) {
    (WINDOW_SIZE.0.min(screen.0), WINDOW_SIZE.1.min(screen.1))
}

/// Shrink the window to the screen when the screen is smaller than the size it opens at.
fn fit_window(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Ok(Some(monitor)) = window.primary_monitor() else {
        return;
    };
    let scale = monitor.scale_factor();
    let screen = (
        f64::from(monitor.size().width) / scale,
        f64::from(monitor.size().height) / scale,
    );
    let (width, height) = window_size_for(screen);
    if (width, height) != WINDOW_SIZE {
        let _ = window.set_size(tauri::LogicalSize::new(width, height));
    }
}

/// Start Desk's window.
pub fn run() {
    // Desk has no console: what the core starts must not open one each. And the core's
    // `paja` (the deny-list hook's binary) is the installed `paja`, never Desk itself.
    paja::platform::set_windowed(paja_found());
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(Launcher::new(paja_program()))
        .on_window_event(|window, event| {
            // Closing while Desk's runs are going asks the person first.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let running = window.state::<Launcher>().running();
                if !running.is_empty() {
                    api.prevent_close();
                    let _ = window.emit(CLOSE_ASKED, running);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            work_list,
            work_run,
            work_record,
            work_answer,
            work_discuss,
            work_draft,
            work_file,
            about,
            repos,
            repo_add,
            repo_remove,
            new_project_check,
            new_project_open,
            projects_unconnected,
            new_project_start,
            new_project_answer,
            new_project_make,
            repo_connect,
            repo_check,
            kaava,
            huolto_status,
            huolto_run,
            huolto_close,
            run_start,
            run_stop,
            pool_status,
            pool_board,
            pool_check_usage,
            pool_workers,
            pool_events,
            settings,
            settings_set,
            models,
            models_set,
            close_desk
        ])
        .setup(|app| {
            watch(app.handle().clone());
            fit_window(app);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Paja Desk could not start its window");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_big_or_as_big_as_the_screen() {
        assert_eq!(window_size_for((2560.0, 1440.0)), (1440.0, 900.0));
        assert_eq!(window_size_for((1366.0, 768.0)), (1366.0, 768.0));
        assert_eq!(window_size_for((1920.0, 800.0)), (1440.0, 800.0));
    }

    /// The plain functions behind the screen (`desk/ui/view.js`) have their tests in
    /// `desk/ui/view.test.js`, run by Node, so the desk CI job (`cargo test -p paja-desk`, on
    /// CI runners that have Node) runs them. Without Node on `PATH` the test says so and passes.
    #[test]
    fn the_screens_view_functions_pass_their_node_tests() {
        let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let out = std::process::Command::new("node")
            .arg("--test")
            .arg("view.test.js")
            .current_dir(&ui)
            .output();
        match out {
            Ok(out) => assert!(
                out.status.success(),
                "node --test desk/ui/view.test.js failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            Err(err) if std::env::var_os("CI").is_some() => panic!(
                "no node on PATH to run desk/ui/view.test.js ({err}); install Node in the CI job"
            ),
            Err(err) => eprintln!("skipped: no node on PATH to run desk/ui/view.test.js ({err})"),
        }
    }

    fn import(home: &Home, repo: &str, number: u64, title: &str) {
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                jono::EV_IMPORTED,
                json!({
                    "repo": repo,
                    "number": number,
                    "title": title,
                    "body": "",
                    "url": format!("https://github.com/{repo}/issues/{number}"),
                }),
            )
            .unwrap();
    }

    #[test]
    fn a_recorded_run_becomes_the_run_view() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        assert_eq!(work_run_in(&home, "acme/app", 3), Value::Null);
        let at = |extra: Value| {
            let mut data = json!({ "repo": "acme/app", "number": 3 });
            data.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            data
        };
        let recorded = [
            (
                jono::EV_STATUS,
                at(json!({ "status": "active", "note": null })),
            ),
            ("run.started", at(json!({ "env": "app-3", "base": "abc" }))),
            (
                "run.step",
                at(json!({ "round": 1, "role": "build", "model": "opus" })),
            ),
            ("run.step", at(json!({ "round": 1, "role": "checks" }))),
            (
                "run.round",
                at(
                    json!({ "round": 1, "verdict": "checks_failed", "detail": "a test failed",
                           "steps": [{ "step": "build", "input_tokens": 1200, "output_tokens": 300,
                                       "cache_read_input_tokens": null,
                                       "cache_creation_input_tokens": null, "cost_usd": 0.25,
                                       "num_turns": 9, "duration_ms": 90000,
                                       "session_id": "s1" }] }),
                ),
            ),
            (
                "run.step",
                at(json!({ "round": 2, "role": "fix", "model": "opus" })),
            ),
        ];
        {
            let lock = home.lock().unwrap();
            for (kind, data) in recorded {
                home.events().append(&lock, kind, data).unwrap();
            }
        }
        let view = work_run_in(&home, "acme/app", 3);
        // No `paja run` holds the item in this test, so the run shows as interrupted.
        assert_eq!(view["state"], "interrupted", "{view}");
        assert_eq!(
            (&view["round"], &view["max_rounds"]),
            (&json!(2), &json!(5))
        );
        assert_eq!(view["step"]["role"], "fix", "{view}");
        assert!(view["step"]["started_ms"].as_u64().unwrap() > 0, "{view}");
        assert_eq!(view["steps"].as_array().unwrap().len(), 3, "{view}");
        let round = &view["rounds"][0];
        assert_eq!(round["verdict"], "checks_failed", "{view}");
        assert_eq!(round["steps"][0]["input_tokens"], 1200, "{view}");
        assert_eq!(round["steps"][0]["cost_usd"], 0.25, "{view}");
        assert_eq!(view["env"], Value::Null, "{view}");
        assert_eq!(view["pr"], Value::Null, "{view}");
    }

    #[test]
    fn the_item_view_gets_the_run_record_as_published() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        let factory_home = dir.path().join("home").display().to_string();
        {
            let lock = home.lock().unwrap();
            home.events()
                .append(
                    &lock,
                    "run.round",
                    json!({ "repo": "acme/app", "number": 3, "round": 1,
                            "verdict": "checks_failed",
                            "detail": format!("failed in {factory_home}, ask @bob") }),
                )
                .unwrap();
        }
        let shown = work_record_in(&home, "acme/app", 3, dir.path());
        let published = shown["published"]
            .as_str()
            .unwrap_or_else(|| panic!("{shown}"));
        assert!(
            published.starts_with("# Run record: #3 Add a login page"),
            "{published}"
        );
        assert!(
            published.contains("#### Round 1: checks_failed"),
            "{published}"
        );
        assert!(
            published.contains("failed in <factory home>, ask"),
            "{published}"
        );
        assert!(!published.contains(&factory_home), "{published}");
        assert!(published.contains("@\u{200b}bob"), "{published}");
        assert!(!published.contains("<!--"), "{published}");
        assert_eq!(shown["number"], 3);
        assert!(work_record_in(&home, "acme/app", 4, dir.path())["error"].is_string());
    }

    #[test]
    fn the_list_command_returns_what_the_cli_prints() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        import(&home, "acme/lib", 1, "Fix the parser");
        {
            let lock = home.lock().unwrap();
            home.events()
                .append(
                    &lock,
                    jono::EV_STATUS,
                    json!({"repo": "acme/app", "number": 3, "status": "escalated", "note": "A or B?"}),
                )
                .unwrap();
        }
        let listed = work_list_in(&home, dir.path());
        // The binary's `--json work list --all` prints exactly this value.
        let out = std::process::Command::new(std::env::var("CARGO").unwrap_or("cargo".into()))
            .args(["run", "-q", "--manifest-path"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"))
            .args(["-p", "paja", "--", "--json", "work", "list", "--all"])
            .env("PAJA_HOME", home.root())
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(listed, cli);
        let items = listed.as_array().unwrap();
        assert_eq!(items.len(), 2, "{listed}");
        let app = items.iter().find(|i| i["repo"] == "acme/app").unwrap();
        assert_eq!(app["status"], "escalated");
        assert_eq!(app["note"], "A or B?");
    }

    #[test]
    fn an_error_is_the_text_the_cli_prints() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        std::fs::write(home.root().join("events.jsonl"), "not json\n").unwrap();
        let listed = work_list_in(&home, dir.path());
        let cli = jono::list_all_from(&home, dir.path()).unwrap_err();
        assert_eq!(listed, json!({ "error": format!("{cli:#}") }));
    }

    /// A fake `gh` for every test (the variable is process-wide): it logs its arguments to
    /// `gh.log` in the checkout it runs in, fails when that checkout has a `gh-down` file, names
    /// the repository `acme/app`, prints a URL for a new issue and an empty list for any `api`
    /// call (no open issues); `repo view` prints the file `name` in the checkout instead when
    /// there is one. It also gives git an identity for the commits New project makes. A shell
    /// script, so Unix only.
    #[cfg(unix)]
    pub(crate) fn fake_gh() {
        use std::os::unix::fs::PermissionsExt;
        static GH: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        GH.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let gh = dir.path().join("gh");
            std::fs::write(
                &gh,
                "#!/bin/sh\ncase \"$1\" in --version|auth) echo 'gh version 2'; exit 0 ;; esac\n\
                 [ -f gh-down ] && { echo 'HTTP 502: Bad Gateway' >&2; exit 1; }\n\
                 echo \"$@\" >> gh.log\n\
                 case \"$1 $2\" in\n\
                 \"repo view\") if [ -f name ]; then cat name; else echo '{\"nameWithOwner\": \"acme/app\"}'; fi ;;\n\
                 \"issue create\") echo https://github.com/acme/app/issues/9 ;;\n\
                 api*) echo '[]' ;;\n\
                 esac\n",
            )
            .unwrap();
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::env::set_var("PAJA_GH", &gh);
            for (name, value) in [
                ("GIT_AUTHOR_NAME", "test"),
                ("GIT_AUTHOR_EMAIL", "test@example.com"),
                ("GIT_COMMITTER_NAME", "test"),
                ("GIT_COMMITTER_EMAIL", "test@example.com"),
            ] {
                std::env::set_var(name, value);
            }
            dir
        });
    }

    /// A home with item 3 of acme/app escalated, and an environment Paja made for it from the
    /// checkout it returns.
    #[cfg(unix)]
    fn escalated_with_checkout(dir: &Path) -> (Home, PathBuf) {
        fake_gh();
        let home = Home::at(dir.join("home")).unwrap();
        let checkout = dir.join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&checkout)
            .status()
            .unwrap();
        assert!(init.success());
        import(&home, "acme/app", 3, "Add a login page");
        let lock = home.lock().unwrap();
        let log = home.events();
        log.append(
            &lock,
            jono::EV_STATUS,
            json!({"repo": "acme/app", "number": 3, "status": "escalated", "note": "A or B?"}),
        )
        .unwrap();
        log.append(
            &lock,
            paja::ahjo::EV_CREATED,
            json!({
                "name": jono::env_name("acme/app", 3),
                "repo": checkout,
                "path": dir.join("env"),
                "branch": "paja/x",
                "base_commit": "0",
                "port_base": 41000,
                "port_count": 10,
                "created_ms": 0,
            }),
        )
        .unwrap();
        (home, checkout)
    }

    /// A log from before items carried a repository: item 3 imported without one, and an
    /// environment made from the git checkout `app` (which the fake `gh` names `acme/app`).
    /// Returns the home and a `cwd` where `gh` fails, like `/` or `System32` for a shortcut.
    #[cfg(unix)]
    fn legacy_log(dir: &Path, with_checkout: bool) -> (Home, PathBuf) {
        let (home, checkout) = escalated_with_checkout(dir);
        let kept: Vec<String> = std::fs::read_to_string(home.root().join("events.jsonl"))
            .unwrap()
            .lines()
            .filter(|line| with_checkout || !line.contains(paja::ahjo::EV_CREATED))
            .map(|line| {
                let mut event: Value = serde_json::from_str(line).unwrap();
                if event["kind"] == jono::EV_IMPORTED || event["kind"] == jono::EV_STATUS {
                    event["data"].as_object_mut().unwrap().remove("repo");
                }
                event.to_string()
            })
            .collect();
        std::fs::write(home.root().join("events.jsonl"), kept.join("\n") + "\n").unwrap();
        assert!(checkout.is_dir());
        let cwd = dir.join("elsewhere");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::write(cwd.join("gh-down"), "").unwrap();
        (home, cwd)
    }

    #[cfg(unix)]
    #[test]
    fn a_legacy_log_lists_from_the_checkout_paja_made_environments_in() {
        let dir = tempfile::tempdir().unwrap();
        let (home, cwd) = legacy_log(dir.path(), true);
        let listed = work_list_in(&home, &cwd);
        let items = listed.as_array().unwrap_or_else(|| panic!("{listed}"));
        assert_eq!(items.len(), 1, "{listed}");
        assert_eq!(items[0]["repo"], "acme/app");
        assert_eq!(items[0]["status"], "escalated");
        let repos = repos_in(&home, &Launcher::new(dir.path().join("no-paja")), &cwd);
        assert!(repos.get("error").is_none(), "{repos}");
    }

    #[cfg(unix)]
    #[test]
    fn a_legacy_log_with_no_checkout_to_ask_returns_the_first_error() {
        let dir = tempfile::tempdir().unwrap();
        let (home, cwd) = legacy_log(dir.path(), false);
        let listed = work_list_in(&home, &cwd);
        let cli = jono::list_all_from(&home, &cwd).unwrap_err();
        assert_eq!(listed, json!({ "error": format!("{cli:#}") }));
    }

    #[cfg(unix)]
    #[test]
    fn answering_records_the_answer_and_queues_the_item() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        let item = work_answer_in(&home, "acme/app", 3, "Use A", dir.path());
        assert_eq!(item["status"], "queued", "{item}");
        assert_eq!(item["answers"][0]["answer"], "Use A", "{item}");
        let answered = home
            .events()
            .read_all()
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == jono::EV_ANSWERED)
            .count();
        assert_eq!(answered, 1);
        let log = std::fs::read_to_string(checkout.join("gh.log")).unwrap();
        assert!(log.contains("issue comment 3"), "{log}");
    }

    #[cfg(unix)]
    #[test]
    fn filing_opens_an_issue_with_the_work_label() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        let filed = work_file_in(&home, "acme/app", "Add search", "Goal: ...", dir.path());
        assert_eq!(
            filed["url"], "https://github.com/acme/app/issues/9",
            "{filed}"
        );
        let log = std::fs::read_to_string(checkout.join("gh.log")).unwrap();
        assert!(
            log.contains("issue create --label factory --title Add search"),
            "{log}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn drafting_nothing_is_the_cores_error_and_records_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        let before = home.events().read_all().unwrap().len();
        let drafted = work_draft_in(&home, "acme/app", "  ", dir.path());
        let core = paja::mestari::draft(&home, &checkout, "  ").unwrap_err();
        assert_eq!(drafted, json!({ "error": format!("{core:#}") }));
        assert_eq!(home.events().read_all().unwrap().len(), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_gh_is_an_error_and_records_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        std::fs::write(checkout.join("gh-down"), "").unwrap();
        let before = home.events().read_all().unwrap().len();
        let answered = work_answer_in(&home, "acme/app", 3, "Use A", dir.path());
        let error = answered["error"].as_str().unwrap_or_default();
        assert!(error.contains("HTTP 502"), "{answered}");
        let filed = work_file_in(&home, "acme/app", "Add search", "Goal", dir.path());
        assert!(
            filed["error"]
                .as_str()
                .unwrap_or_default()
                .contains("HTTP 502"),
            "{filed}"
        );
        assert_eq!(home.events().read_all().unwrap().len(), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_remembered_checkout_of_another_repository_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        // The fake gh names every checkout acme/app, so one remembered for acme/other is stale.
        let (home, checkout) = escalated_with_checkout(dir.path());
        import(&home, "acme/other", 3, "Same number elsewhere");
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                paja::ahjo::EV_CREATED,
                json!({
                    "name": jono::env_name("acme/other", 3),
                    "repo": checkout,
                    "path": dir.path().join("env2"),
                    "branch": "paja/y",
                    "base_commit": "0",
                    "port_base": 41010,
                    "port_count": 10,
                    "created_ms": 0,
                }),
            )
            .unwrap();
        drop(lock);
        let answered = work_answer_in(&home, "acme/other", 3, "Use A", dir.path());
        let error = answered["error"].as_str().unwrap_or_default();
        assert!(
            error.contains("doesn't know where acme/other is checked out"),
            "{answered}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_stale_newest_checkout_falls_back_to_an_older_one() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        // A newer checkout remembered for acme/app whose remote now names another repository.
        let moved = dir.path().join("moved");
        std::fs::create_dir_all(&moved).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&moved)
            .status()
            .unwrap();
        assert!(init.success());
        std::fs::write(moved.join("name"), r#"{"nameWithOwner": "acme/elsewhere"}"#).unwrap();
        import(&home, "acme/app", 4, "Add a logout page");
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                paja::ahjo::EV_CREATED,
                json!({
                    "name": jono::env_name("acme/app", 4),
                    "repo": moved,
                    "path": dir.path().join("env2"),
                    "branch": "paja/y",
                    "base_commit": "0",
                    "port_base": 41010,
                    "port_count": 10,
                    "created_ms": 0,
                }),
            )
            .unwrap();
        drop(lock);
        let item = work_answer_in(&home, "acme/app", 3, "Use A", dir.path());
        assert_eq!(item["status"], "queued", "{item}");
        let log = std::fs::read_to_string(checkout.join("gh.log")).unwrap();
        assert!(log.contains("issue comment 3"), "{log}");
        // Paja only asked the moved checkout which repository it is.
        let asked = std::fs::read_to_string(moved.join("gh.log")).unwrap();
        assert!(!asked.contains("issue"), "{asked}");
        // Asking about one checkout only, Desk stops at the stale one: the older one isn't tried.
        let error = checkout_within(&home, "acme/app", dir.path(), 1).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("doesn't know where acme/app is checked out"),
            "{error}"
        );
        assert_eq!(
            checkout_within(&home, "acme/app", dir.path(), 2).unwrap(),
            checkout
        );
    }

    /// A newer checkout remembered for acme/app whose remote now names another repository.
    #[cfg(unix)]
    fn moved_checkout(home: &Home, dir: &Path) -> PathBuf {
        let moved = dir.join("moved");
        std::fs::create_dir_all(&moved).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&moved)
            .status()
            .unwrap();
        assert!(init.success());
        std::fs::write(moved.join("name"), r#"{"nameWithOwner": "acme/elsewhere"}"#).unwrap();
        import(home, "acme/app", 4, "Add a logout page");
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                paja::ahjo::EV_CREATED,
                json!({
                    "name": jono::env_name("acme/app", 4),
                    "repo": moved,
                    "path": dir.join("env2"),
                    "branch": "paja/y",
                    "base_commit": "0",
                    "port_base": 41010,
                    "port_count": 10,
                    "created_ms": 0,
                }),
            )
            .unwrap();
        moved
    }

    #[cfg(unix)]
    #[test]
    fn the_repository_list_names_the_older_checkout_when_the_newest_moved() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        moved_checkout(&home, dir.path());
        let launcher = Launcher::new(dir.path().join("no-paja"));
        let listed = repos_in(&home, &launcher, dir.path());
        assert_eq!(listed[0]["repo"], "acme/app", "{listed}");
        assert_eq!(listed[0]["checkout"], json!(checkout), "{listed}");
        assert_eq!(listed[0]["checkout_error"], Value::Null, "{listed}");
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_added_between_two_lists_shows_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (home, _) = escalated_with_checkout(dir.path());
        import(&home, "acme/lib", 1, "Fix the parser");
        let launcher = Launcher::new(dir.path().join("no-paja"));
        let first = repos_in(&home, &launcher, dir.path());
        assert_eq!(first[1]["checkout"], Value::Null, "{first}");
        // A checkout of acme/lib, added under Repositories (a sync records `work.checkout`).
        let lib = dir.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&lib)
            .status()
            .unwrap();
        assert!(init.success());
        std::fs::write(lib.join("name"), r#"{"nameWithOwner": "acme/lib"}"#).unwrap();
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                jono::EV_CHECKOUT,
                json!({ "repo": "acme/lib", "path": lib }),
            )
            .unwrap();
        drop(lock);
        let second = repos_in(&home, &launcher, dir.path());
        assert_eq!(second[1]["checkout"], json!(lib), "{second}");
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_gh_keeps_the_checkout_in_the_list_with_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        std::fs::write(checkout.join("gh-down"), "").unwrap();
        let launcher = Launcher::new(dir.path().join("no-paja"));
        let listed = repos_in(&home, &launcher, dir.path());
        assert_eq!(listed[0]["checkout"], json!(checkout), "{listed}");
        let error = listed[0]["checkout_error"].as_str().unwrap_or_default();
        assert!(error.contains("HTTP 502"), "{listed}");
    }

    #[cfg(unix)]
    #[test]
    fn a_repository_name_differing_only_in_case_is_the_same_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        // An environment's name hashes the repository's exact spelling, so only a remembered
        // checkout (from a sync) is found under another case.
        let lock = home.lock().unwrap();
        home.events()
            .append(
                &lock,
                jono::EV_CHECKOUT,
                json!({ "repo": "acme/app", "path": checkout }),
            )
            .unwrap();
        drop(lock);
        assert_eq!(
            checkout_within(&home, "Acme/App", dir.path(), 1).unwrap(),
            checkout
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_run_check_blocks_starting_a_run() {
        let dir = tempfile::tempdir().unwrap();
        // The check runs in this process: on the host, so a developer's own `sbx` on PATH is
        // never probed (pinned for every test here, which none minds).
        paja::sandbox::pin(&paja::sandbox::Choice {
            program: None,
            why: paja::sandbox::Why::Off,
            cause: None,
        });
        // The checkout has no `origin` and so no default branch to read, which Ahjo's checks fail.
        let (home, _) = escalated_with_checkout(dir.path());
        let launcher = Launcher::new(dir.path().join("no-paja"));
        let started = run_start_in(&home, &launcher, "acme/app", false, None, dir.path());
        let error = started["error"].as_str().unwrap_or_default();
        assert!(error.contains("the run check found"), "{started}");
        // Each failure names its part.
        assert!(error.contains("\nAhjo origin: "), "{started}");
        assert!(launcher.running().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_repository_list_has_each_repository_with_its_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let (home, checkout) = escalated_with_checkout(dir.path());
        import(&home, "acme/lib", 1, "Fix the parser");
        let launcher = Launcher::new(dir.path().join("no-paja"));
        let listed = repos_in(&home, &launcher, dir.path());
        assert_eq!(listed[0]["repo"], "acme/app", "{listed}");
        assert_eq!(listed[0]["checkout"], json!(checkout), "{listed}");
        assert_eq!(listed[0]["runs"]["desk"], false, "{listed}");
        assert_eq!(listed[1]["repo"], "acme/lib", "{listed}");
        assert_eq!(listed[1]["checkout"], Value::Null, "{listed}");
    }

    #[test]
    fn a_renamed_or_removed_repository_leaves_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 1, "Add a login page");
        import(&home, "acme/old", 2, "Fix the parser");
        import(&home, "acme/lib", 3, "Speed it up");
        let lock = home.lock().unwrap();
        let renamed = json!({ "from": "acme/old", "to": "acme/new" });
        let kind = paja::events::repos::EV_RENAMED;
        home.events().append(&lock, kind, renamed).unwrap();
        drop(lock);
        let removed = repo_remove_in(&home, "acme/lib");
        assert_eq!(removed, json!({ "repo": "acme/lib", "removed": true }));
        let unknown = repo_remove_in(&home, "acme/none");
        assert!(unknown["error"].as_str().is_some(), "{unknown}");

        let launcher = Launcher::new(dir.path().join("no-paja"));
        let listed = repos_in(&home, &launcher, dir.path());
        let names: Vec<&str> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|repo| repo["repo"].as_str())
            .collect();
        assert_eq!(names, ["acme/app", "acme/new"], "{listed}");
        let items = list_items(&home, dir.path()).unwrap();
        let repos: Vec<&str> = items.iter().map(|item| item.repo.as_str()).collect();
        assert_eq!(repos, ["acme/app", "acme/new"]);
    }

    #[test]
    fn a_repository_desk_has_no_checkout_for_says_where_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        let answered = work_answer_in(&home, "acme/app", 3, "Use A", dir.path());
        let error = answered["error"].as_str().unwrap_or_default();
        assert!(
            error.contains("doesn't know where acme/app is checked out"),
            "{answered}"
        );
    }

    #[test]
    fn the_worker_count_desk_sets_is_the_one_paja_reads() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        assert_eq!(
            pool_workers_in(&home, "acme/app", None)["workers"],
            Value::Null
        );
        let set = pool_workers_in(&home, "acme/app", Some(2));
        assert_eq!(set["workers"], 2, "{set}");
        assert_eq!(set["running"], false, "{set}");
        // The same as `paja factory workers` and `paja factory status` read.
        let workers = paja::mestari::pool::workers(&home, "acme/app", None).unwrap();
        assert_eq!(workers.workers, Some(2));
        let status = pool_status_in(&home, "acme/app");
        let core = paja::mestari::pool::status(&home, "acme/app").unwrap();
        assert_eq!(status, serde_json::to_value(core).unwrap());
        assert_eq!(status["target"], 2, "{status}");
        assert_eq!(status["waiting"][0]["number"], 3, "{status}");
        assert!(pool_workers_in(&home, "acme/app", Some(99))["error"].is_string());
        // The board Desk draws is `paja factory board`'s: the stopped factory's item is ready.
        let board = pool_board_in(&home, "acme/app");
        assert_eq!(board["ready"][0]["number"], 3, "{board}");
        assert_eq!(
            board["workers"].as_array().map(Vec::len),
            Some(2),
            "{board}"
        );
    }

    #[test]
    fn the_settings_desk_saves_are_the_ones_paja_reads() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let shown = settings_in(&home);
        assert_eq!(
            shown,
            serde_json::to_value(paja::settings::show(&home).unwrap()).unwrap()
        );
        assert_eq!(shown["settings"][0]["key"], "session-limit", "{shown}");
        let set = settings_set_in(&home, "session-limit", Some("85"));
        assert_eq!(set["settings"][0]["value"], 85, "{set}");
        let read = paja::settings::Settings::read(&home).unwrap();
        assert_eq!(read.session_limit, Some(85));
        let refused = settings_set_in(&home, "session-limit", Some("150"));
        assert!(
            refused["error"].as_str().unwrap().contains("from 1 to 100"),
            "{refused}"
        );
        let reset = settings_set_in(&home, "session-limit", None);
        assert_eq!(reset["settings"][0]["value"], Value::Null, "{reset}");
    }

    #[test]
    fn the_models_desk_chooses_are_the_ones_paja_runs() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let shown = models_in(&home, "acme/app");
        assert_eq!(shown["roles"][0]["role"], "build", "{shown}");
        assert_eq!(shown["roles"][0]["model"], Value::Null, "{shown}");
        let set = models_set_in(&home, "acme/app", "plan", Some("fable"), Some("high"));
        let plan = set["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["role"] == "plan")
            .unwrap()
            .clone();
        assert_eq!(
            (plan["model"].clone(), plan["effort"].clone()),
            (json!("fable"), json!("high")),
            "{set}"
        );
        let events = home.events().read_all().unwrap();
        let chosen = paja::settings::model_choices(&events, "acme/app");
        assert_eq!(chosen["plan"].model, "fable");
        // Another repository's roles are its own.
        assert!(paja::settings::model_choices(&events, "acme/lib").is_empty());
        let refused = models_set_in(&home, "acme/app", "plan", Some("--dangerously"), None);
        assert!(
            refused["error"]
                .as_str()
                .unwrap_or_default()
                .contains("plain model name"),
            "{refused}"
        );
        let reset = models_set_in(&home, "acme/app", "plan", None, None);
        let plan = reset["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["role"] == "plan")
            .unwrap()
            .clone();
        assert_eq!(plan["model"], Value::Null, "{reset}");
    }

    #[test]
    fn the_pool_stream_holds_the_repositorys_pool_and_run_events_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        import(&home, "acme/app", 3, "Add a login page");
        pool_workers_in(&home, "acme/app", Some(2));
        pool_workers_in(&home, "acme/other", Some(4));
        {
            let lock = home.lock().unwrap();
            home.events()
                .append(
                    &lock,
                    "run.step",
                    json!({"repo": "acme/app", "number": 3, "round": 1, "role": "build"}),
                )
                .unwrap();
        }
        let stream = pool_events_in(&home, "acme/app", 10);
        let kinds: Vec<&str> = stream
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["run.step", "pool.workers"]);
        assert_eq!(
            pool_events_in(&home, "acme/app", 1)
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn desk_and_paja_share_one_version() {
        // The installer carries both, and Desk warns when they differ.
        let conf: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            conf["version"],
            env!("CARGO_PKG_VERSION"),
            "desk/tauri.conf.json"
        );
        let core = include_str!("../../../crates/paja/Cargo.toml");
        let line = core.lines().find(|l| l.starts_with("version = ")).unwrap();
        assert_eq!(
            line,
            format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
            "crates/paja/Cargo.toml"
        );
    }

    #[test]
    fn about_names_the_paja_it_found_and_whether_it_matches() {
        let dir = tempfile::tempdir().unwrap();
        // A program that prints what `paja --json --version` does: a shell script on Unix, a
        // batch file on Windows.
        let fake = |name: &str, version: &str| {
            let reply = format!("{{\"version\": \"{version}\", \"commit\": \"abc\"}}");
            #[cfg(unix)]
            let path = {
                use std::os::unix::fs::PermissionsExt;
                let path = dir.path().join(name);
                std::fs::write(&path, format!("#!/bin/sh\necho '{reply}'\n")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
                path
            };
            #[cfg(windows)]
            let path = {
                let path = dir.path().join(format!("{name}.cmd"));
                std::fs::write(&path, format!("@echo {reply}\r\n")).unwrap();
                path
            };
            path
        };
        let same = fake("same", env!("CARGO_PKG_VERSION"));
        let old = fake("old", "0.0.1");
        let missing = dir.path().join("missing");
        let found = about_with(&[missing.clone(), same.clone()]);
        assert_eq!(found["paja"], env!("CARGO_PKG_VERSION"), "{found}");
        assert_eq!(found["matches"], true, "{found}");
        assert_eq!(found["paja_path"], json!(same));
        let differs = about_with(&[old]);
        assert_eq!(differs["matches"], false, "{differs}");
        let none = about_with(&[missing]);
        assert_eq!(none["paja"], Value::Null, "{none}");
    }

    #[test]
    fn a_bare_program_name_is_shown_where_path_finds_it() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("paja"), "").unwrap();
        let path = std::env::join_paths([dir.path().join("empty"), bin.clone()]).unwrap();
        assert_eq!(shown_path(Path::new("paja"), Some(&path)), bin.join("paja"));
        // Not on PATH: the name as given. A path with a folder is kept as it is.
        assert_eq!(
            shown_path(Path::new("other"), Some(&path)),
            PathBuf::from("other")
        );
        let full = dir.path().join("x").join("paja");
        assert_eq!(shown_path(&full, None), full);
    }

    #[test]
    fn desk_runs_the_paja_next_to_it_then_the_one_on_path_and_never_a_bare_name() {
        let tmp = tempfile::tempdir().unwrap();
        let (desk_dir, bin) = (tmp.path().join("desk"), tmp.path().join("bin"));
        std::fs::create_dir_all(&desk_dir).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let path = std::env::join_paths([&bin]).unwrap();
        let candidates = [desk_dir.join("paja"), PathBuf::from("paja")];
        assert_eq!(paja_found_in(&candidates, Some(&path)), None);
        std::fs::write(bin.join("paja"), "").unwrap();
        assert_eq!(
            paja_found_in(&candidates, Some(&path)),
            Some(bin.join("paja"))
        );
        std::fs::write(desk_dir.join("paja"), "").unwrap();
        assert_eq!(
            paja_found_in(&candidates, Some(&path)),
            Some(desk_dir.join("paja"))
        );
    }

    #[test]
    fn the_fingerprint_changes_when_an_event_is_appended() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let path = home.root().join("events.jsonl");
        assert_eq!(fingerprint(&path), None);
        import(&home, "acme/app", 1, "One");
        let first = fingerprint(&path);
        assert!(first.is_some());
        import(&home, "acme/app", 2, "Two");
        assert_ne!(fingerprint(&path), first);
    }
}
