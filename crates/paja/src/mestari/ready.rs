//! `paja run --check`: Mestari asks every part whether a run of this repository can start, before
//! it fails partway. Each check belongs to the part it is about (Jono's GitHub sign-in, Ahjo's
//! git and sandbox, Mestari's `claude` and hook, Vasara's checks and CI, Paja's home folder), and
//! comes with its fix. Changes nothing in the repository. `paja doctor` is the same check under
//! its old name.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;

use crate::ahjo;
use crate::home::Home;
use crate::jono;
use crate::sandbox::UnattendedHost;

mod vasara;

/// How one check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Paja runs, but the person should know.
    Warning,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warning => "warning",
            Status::Failed => "failed",
        }
    }
}

/// The part of Paja a check is about. The order is the order the report lists them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Part {
    /// The home folder that holds the event log and the hook.
    Paja,
    Jono,
    Ahjo,
    Mestari,
    Vasara,
}

impl Part {
    pub fn as_str(self) -> &'static str {
        match self {
            Part::Paja => "Paja",
            Part::Jono => "Jono",
            Part::Ahjo => "Ahjo",
            Part::Mestari => "Mestari",
            Part::Vasara => "Vasara",
        }
    }
}

/// A check's part and name.
type Name = (Part, &'static str);

const HOME_FOLDER: Name = (Part::Paja, "home folder");
const GH: Name = (Part::Jono, "gh");
const GH_SIGN_IN: Name = (Part::Jono, "gh sign-in");
const WORK_LABEL: Name = (Part::Jono, "work label");
const GIT: Name = (Part::Ahjo, "git");
const SH: Name = (Part::Ahjo, "sh");
const REPOSITORY: Name = (Part::Ahjo, "repository");
const ORIGIN: Name = (Part::Ahjo, "origin");
const DEFAULT_BRANCH: Name = (Part::Ahjo, "default branch");
const ORIGIN_HEAD: Name = (Part::Ahjo, "origin/HEAD");
const ENVIRONMENTS: Name = (Part::Ahjo, "environments");
const SANDBOX: Name = (Part::Ahjo, "sandbox");
const CLAUDE: Name = (Part::Mestari, "claude");
const CLAUDE_SIGN_IN: Name = (Part::Mestari, "claude sign-in");
const HOOK: Name = (Part::Mestari, "deny-list hook");
const USAGE_WINDOW: Name = (Part::Mestari, "usage window");
/// Mestari pushes branches and merges pull requests.
const GH_ACCESS: Name = (Part::Mestari, "gh access");
const MODELS: Name = (Part::Mestari, "models");
/// How much of each agent session is published (`.paja/open`).
const OPEN: Name = (Part::Mestari, "open");
const CI: Name = (Part::Vasara, "ci");

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub part: Part,
    pub name: String,
    pub status: Status,
    pub detail: String,
    /// What to do about a warning or failure; null when the check is ok.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
    /// No check failed (warnings don't count).
    pub ok: bool,
    /// Where the errors and their fixes are explained.
    pub help: &'static str,
}

/// The troubleshooting guide in Paja's public repository, which works wherever `paja` runs.
pub const TROUBLESHOOTING_URL: &str =
    "https://github.com/eppu-peltonen/paja/blob/main/docs/troubleshooting.md";

/// Where Paja's issues are filed.
const ISSUES_URL: &str = "https://github.com/eppu-peltonen/paja/issues";

fn ok((part, name): Name, detail: impl Into<String>) -> Check {
    Check {
        part,
        name: name.into(),
        status: Status::Ok,
        detail: detail.into(),
        fix: None,
    }
}

fn failed((part, name): Name, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        part,
        name: name.into(),
        status: Status::Failed,
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

fn warning(name: Name, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        status: Status::Warning,
        ..failed(name, detail, fix)
    }
}

/// Run `cmd` with no stdin and no prompts; `Err` is why it couldn't start.
fn run(cmd: &mut Command) -> std::result::Result<Output, String> {
    crate::platform::own_process_group(cmd)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| err.to_string())
}

fn text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    let text = text.trim();
    // A long error would bury the other checks.
    text.lines().take(4).collect::<Vec<_>>().join(" ")
}

/// Non-empty lines that are not `#` comments.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Run every check for the repository at `repo`.
pub fn check(home: &Home, repo: &Path) -> Result<Report> {
    let repo = std::path::absolute(repo)?;
    let mut checks = Vec::new();
    machine(home, &repo, &mut checks);
    repository(home, &repo, &mut checks);
    checks.push(left_over_environments(home, &repo));
    let unattended = crate::settings::Settings::read(home)
        .unwrap_or_default()
        .unattended_host();
    sandbox(&mut checks, unattended);
    // Grouped by part; within a part, in the order they ran (`gh` before its sign-in).
    checks.sort_by_key(|c| c.part);
    let ok = checks.iter().all(|c| c.status != Status::Failed);
    Ok(Report {
        checks,
        ok,
        help: TROUBLESHOOTING_URL,
    })
}

#[expect(clippy::too_many_lines, reason = "split: one fn per program checked")]
fn machine(home: &Home, repo: &Path, checks: &mut Vec<Check>) {
    // git
    match run(ahjo::git_command().arg("--version")) {
        Ok(out) if out.status.success() => checks.push(ok(GIT, text(&out))),
        _ => checks.push(failed(
            GIT,
            "`git` did not run",
            "install Git (https://git-scm.com/downloads) and open a new terminal",
        )),
    }
    if cfg!(windows) {
        match crate::platform::posix_shell() {
            Ok(sh) => checks.push(ok(SH, sh.display().to_string())),
            Err(err) => checks.push(failed(
                SH,
                format!("{err:#}"),
                "install Git for Windows (https://git-scm.com/downloads/win), or set \
                 CLAUDE_CODE_GIT_BASH_PATH to its bash.exe",
            )),
        }
    }
    // gh
    let gh = crate::gh::program();
    match run(crate::platform::command(&gh).arg("--version")) {
        Ok(out) if out.status.success() => {
            checks.push(ok(
                GH,
                text(&out).lines().next().unwrap_or("gh").to_string(),
            ));
            match run(crate::platform::command(&gh).args(["auth", "status"])) {
                Ok(out) if out.status.success() => checks.push(ok(GH_SIGN_IN, "signed in")),
                Ok(out) => checks.push(failed(
                    GH_SIGN_IN,
                    format!("`{gh} auth status` failed: {}", text(&out)),
                    format!("run `{gh} auth login`"),
                )),
                Err(err) => checks.push(failed(
                    GH_SIGN_IN,
                    format!("running `{gh} auth status`: {err}"),
                    format!("run `{gh} auth login`"),
                )),
            }
        }
        _ => checks.push(failed(
            GH,
            format!("`{gh}` did not run"),
            "install the GitHub CLI (https://cli.github.com), then run `gh auth login`",
        )),
    }
    // claude
    let claude = super::agent::claude_program();
    // Whether the account has a usage window, from `claude auth status`; assumed until it says.
    let mut windowed = true;
    match run(crate::platform::command(&claude).arg("--version")) {
        Ok(out) if out.status.success() => {
            checks.push(claude_version(&claude, text(&out)));
            match run(crate::platform::command(&claude).args(["auth", "status"])) {
                Ok(out) if out.status.success() => {
                    windowed = has_window(&String::from_utf8_lossy(&out.stdout));
                    checks.push(ok(CLAUDE_SIGN_IN, "signed in"));
                }
                Ok(out) => checks.push(failed(
                    CLAUDE_SIGN_IN,
                    format!("`{claude} auth status` failed: {}", text(&out)),
                    format!("run `{claude}` once and sign in, then exit"),
                )),
                Err(err) => checks.push(failed(
                    CLAUDE_SIGN_IN,
                    format!("running `{claude} auth status`: {err}"),
                    format!("run `{claude}` once and sign in, then exit"),
                )),
            }
        }
        _ => checks.push(failed(
            CLAUDE,
            format!("`{claude}` did not run"),
            "install Claude Code (https://claude.ai/install), then run `claude` once to sign in",
        )),
    }
    // The hook and the home folder.
    match crate::mestari::check_hook(home, repo) {
        Ok(()) => checks.push(ok(HOOK, "blocks `git push` and allows `git status`")),
        Err(err) => checks.push(failed(
            HOOK,
            format!("{err:#}"),
            "install the newer release, or rebuild Paja (`cargo install --path crates/paja`), \
             and fix what the detail names",
        )),
    }
    let dir = home.root();
    match crate::platform::check_private_dir(dir) {
        Ok(()) => checks.push(ok(
            HOME_FOLDER,
            format!("{} is private to this user", dir.display()),
        )),
        Err(err) => {
            let why = err.to_string();
            // The Windows message ends with advice for the hook's folder, not for the home.
            let why = why
                .split_once(", so another account")
                .map_or(why.clone(), |(a, _)| {
                    format!("{a}, so another account could change what's in it")
                });
            let fix = if cfg!(windows) {
                windows_home_fix(&dir.display().to_string(), &why, &windows_account())
            } else {
                format!("run `chmod 700 \"{}\"`", dir.display())
            };
            checks.push(failed(HOME_FOLDER, why, fix));
        }
    }
    checks.push(match home.events().read_all() {
        Ok(events) => usage_window(&events, &claude, windowed),
        Err(err) => warning(
            USAGE_WINDOW,
            format!("couldn't read the event log: {err:#}"),
            format!("check {}", home.root().display()),
        ),
    });
}

/// This Windows account as `icacls` takes it: its SID with a `*` in front, which is exact for
/// any kind of account and holds no character a shell would read (cmd's `%USERNAME%` stays as
/// it is in PowerShell, and PowerShell's `$env:USERNAME` in cmd).
fn windows_account() -> String {
    match crate::platform::current_user_sid() {
        Some(sid) => format!("*{sid}"),
        // Only when Windows can't say: the person puts their account's name in its place.
        None => "<your account name, as whoami prints it>".into(),
    }
}

/// The commands that make the Windows home folder `dir` this account's own, for the reason
/// `why` the check gave. They name `account` outright, so they run the same in cmd and
/// PowerShell, unless the path holds a character one of them reads, which the text then says.
/// The grant comes first, so the account keeps its access if the second command fails;
/// removing what is inherited then leaves only it. Another owner (an elevated account's
/// folders belong to Administrators) is replaced first, and an account let in by name is
/// removed by the person, as icacls shows it.
fn windows_home_fix(dir: &str, why: &str, account: &str) -> String {
    let grant = format!(
        "`icacls \"{dir}\" /grant \"{account}:(OI)(CI)F\"` and then `icacls \"{dir}\" \
         /inheritance:r`"
    );
    let fix = if why.contains("is owned by another account") {
        format!("run `icacls \"{dir}\" /setowner \"{account}\"`, then {grant}")
    } else if why.contains("lets another account in") {
        format!(
            "run {grant}, then `icacls \"{dir}\"` and, for each account it lists besides you, \
             SYSTEM and Administrators, `icacls \"{dir}\" /remove \"<that account>\"`"
        )
    } else {
        format!("run {grant}")
    };
    let powershell = dir.contains(['$', '`']);
    let cmd = dir.contains('%');
    match (powershell, cmd) {
        (true, false) => {
            format!("{fix} (in cmd: PowerShell reads the `$` or backtick in the path)")
        }
        (false, true) => format!("{fix} (in PowerShell: cmd reads the `%` in the path)"),
        (true, true) => format!(
            "{fix} (in PowerShell, with the path in single quotes instead of double: each shell \
             reads a character in it)"
        ),
        (false, false) => fix,
    }
}

/// How many of the latest agent steps the usage window check reads.
const WINDOW_STEPS: usize = 5;

/// Whether `claude auth status` (JSON) says the account has a usage window to report: signed
/// in to a Claude subscription, not with an API key or through a cloud provider. Output that
/// isn't the JSON expected counts as a subscription, so the check still runs.
fn has_window(status: &str) -> bool {
    let Ok(status) = serde_json::from_str::<Value>(status) else {
        return true;
    };
    let provider = status["apiProvider"].as_str().unwrap_or("firstParty");
    let method = status["authMethod"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    provider == "firstParty" && !method.contains("api")
}

/// Whether Claude Code's results tell Paja the usage window. The window comes from the
/// `rate_limit_event` messages of `claude -p --output-format stream-json`, whose shape Paja
/// assumes; if a Claude Code prints it differently, no step records a window and a nearly used
/// one never holds a build back, silently. So the latest agent steps that ran a session are
/// read: none at all is ok (nothing has run yet), and none of them with a window is a warning.
/// `windowed` is false for an account with no window (an API key, a cloud provider).
fn usage_window(events: &[crate::events::Event], claude: &str, windowed: bool) -> Check {
    let name = USAGE_WINDOW;
    if !windowed {
        return ok(
            name,
            "signed in with an API key or through a cloud provider: there is no usage window to \
             report",
        );
    }
    let mut steps: Vec<_> = crate::mestari::StepUsage::recorded(events)
        // A step that ran a session; one that never started has nothing to report.
        .filter(|s| s.session_id.is_some())
        .collect();
    steps.drain(..steps.len().saturating_sub(WINDOW_STEPS));
    let Some(latest) = steps.iter().rfind(|s| s.reports_window()) else {
        if steps.is_empty() {
            return ok(name, "no agent step has run yet");
        }
        return warning(
            name,
            format!(
                "the latest {} agent step{} reported no usage window, so a nearly used window \
                 can't hold a build back before Claude Code's limit cuts it off",
                steps.len(),
                if steps.len() == 1 { "" } else { "s" }
            ),
            format!(
                "run `{claude} update`. If Claude Code is current, file an issue at {ISSUES_URL} \
                 with the `rate_limit_event` line that `{claude} -p --output-format stream-json \
                 --verbose hi` prints: Paja reads the window from its `rate_limit_info`. Billed \
                 per token (an API key, a Console sign-in), there is no window and this warning \
                 doesn't apply"
            ),
        );
    };
    let mut detail = format!(
        "the latest step that reported a window had {}",
        latest.window_status.as_deref().unwrap_or("no status")
    );
    if let Some(used) = latest.window_used_percent {
        detail.push_str(&format!(", {used:.0}% used"));
    }
    ok(name, detail)
}

/// Environments whose work item's issue was closed: a parked item keeps its environment (so the
/// builder's edits survive the question), and one with uncommitted changes is kept when its
/// issue is closed instead of answered. An item still marked active counts once no run holds
/// it (the run crashed or was killed). An item from a log written before items carried their
/// repository, or of the repository whose checkout `repo` is in, matches the `work-<n>`
/// environment of its number made there, as releases before names carried the repository did.
fn left_over_environments(home: &Home, repo: &Path) -> Check {
    let name = ENVIRONMENTS;
    let found = (|| -> Result<Vec<String>> {
        let events = home.events().read_all()?;
        let envs = ahjo::replay(&events)?;
        // Made in this checkout: the check may run from a folder inside it.
        let checkout = jono::checkout_top(repo)?;
        let here = |env: &ahjo::Env| jono::same_dir(&env.repo, &checkout);
        // A `work-<n>` is the item's only when the log shows the item last ran there.
        let ours = |item: &jono::WorkItem| {
            item.repo.is_empty() || jono::ran_in_work_n(&events, &item.repo, item.number)
        };
        let mut left = Vec::new();
        for item in jono::replay(&events, "")?.values() {
            if item.open {
                continue;
            }
            // An item from before items carried their repository can't be held by a run, which
            // records the repository first.
            if item.status == jono::Status::Active
                && !item.repo.is_empty()
                && home.run_held(&item.repo, item.number)?
            {
                continue;
            }
            if !item.repo.is_empty() && envs.contains_key(&item.env_name()) {
                left.push(item.env_name());
            }
            // Releases before names carried the repository named an item's environment
            // `work-<n>`: the item's when it was made in this checkout and the log shows the item
            // last ran there (or the log names no repository).
            let plain = format!("work-{}", item.number);
            if envs.get(&plain).is_some_and(&here) && ours(item) {
                left.push(plain);
            }
        }
        left.sort();
        left.dedup();
        Ok(left)
    })();
    match found {
        Ok(left) if left.is_empty() => ok(name, "none is left over from a closed item"),
        Ok(left) => warning(
            name,
            format!(
                "{} left over from closed items, still holding worktrees and ports: {}",
                if left.len() == 1 {
                    "1 environment is"
                } else {
                    "environments are"
                },
                left.join(", ")
            ),
            format!(
                "if the work isn't needed, run {}; it keeps the branch, and refuses while the \
                 worktree has uncommitted changes (add --force to discard them)",
                left.iter()
                    .map(|env| format!("`paja env remove {env}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        Err(err) => warning(
            name,
            format!("couldn't check: {err:#}"),
            format!("check {}", home.root().display()),
        ),
    }
}

/// Where the latest Claude Code release is looked up: an `http(s)` URL (fetched with `curl`) or a
/// file path, which holds the answer for tests and offline setups.
pub const LATEST_VAR: &str = "PAJA_CLAUDE_LATEST";
const LATEST_URL: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";

/// The dotted number at the start of the first word that has one, e.g. `2.0.0` in
/// `2.0.0 (Claude Code)`.
fn parse_version(text: &str) -> Option<Vec<u64>> {
    text.split(|c: char| c.is_whitespace() || c == '"' || c == 'v')
        .find_map(|word| {
            let parts: Option<Vec<u64>> = word.split('.').map(|p| p.parse().ok()).collect();
            parts.filter(|p| p.len() >= 2)
        })
}

/// Whether version `a` comes before `b`, a missing part counting as 0, so `2.0` and `2.0.0` are
/// the same release.
fn older(a: &[u64], b: &[u64]) -> bool {
    let len = a.len().max(b.len());
    let padded = |v: &[u64]| {
        (0..len)
            .map(|i| v.get(i).copied().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    padded(a) < padded(b)
}

/// The latest released version, or why it couldn't be found. Never waits more than a few seconds.
fn latest_version() -> std::result::Result<Vec<u64>, String> {
    let source = std::env::var(LATEST_VAR).unwrap_or_else(|_| LATEST_URL.to_string());
    let body = if source.starts_with("http://") || source.starts_with("https://") {
        let out = run(crate::platform::command("curl").args([
            "-fsS",
            "--connect-timeout",
            "3",
            "--max-time",
            "5",
            &source,
        ]))?;
        if !out.status.success() {
            return Err(text(&out));
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        std::fs::read_to_string(&source).map_err(|e| format!("reading {source}: {e}"))?
    };
    // The registry answers JSON with a `version`; a plain version number works too.
    let version = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .unwrap_or(body);
    parse_version(&version).ok_or_else(|| format!("no version in the answer: {}", version.trim()))
}

/// The Claude Code check: it runs, and is it current? Agents get Anthropic's safety updates only
/// through Claude Code updates, so an old one is a warning. A lookup that fails stays ok.
fn claude_version(claude: &str, installed_text: String) -> Check {
    let Some(installed) = parse_version(&installed_text) else {
        return ok(CLAUDE, installed_text);
    };
    match latest_version() {
        Ok(latest) if older(&installed, &latest) => {
            let latest = latest
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(".");
            warning(
                CLAUDE,
                format!("{installed_text}; the latest release is {latest}"),
                format!(
                    "run `{claude} update`; agents get Anthropic's safety updates only through \
                     Claude Code updates"
                ),
            )
        }
        Ok(_) => ok(CLAUDE, format!("{installed_text} (up to date)")),
        Err(why) => ok(
            CLAUDE,
            format!("{installed_text} (could not check for a newer release: {why})"),
        ),
    }
}

/// `path` as `rev` has it: `None` when the file isn't there (see [`ahjo::show_at`]).
fn show(repo: &Path, rev: &str, path: &str) -> std::result::Result<Option<String>, String> {
    ahjo::show_at(repo, rev, path).map_err(|e| format!("{e:#}"))
}

#[expect(clippy::too_many_lines, reason = "split: one fn per part checked")]
fn repository(home: &Home, repo: &Path, checks: &mut Vec<Check>) {
    let proof = match ahjo::untampered(home, repo) {
        Ok(proof) => proof,
        Err(err) => {
            checks.push(failed(
                REPOSITORY,
                format!("{err:#}"),
                "run `paja run --check` inside the repository's checkout, or pass --repo",
            ));
            return;
        }
    };
    let git = |args: &[&str]| run(ahjo::git_command().arg("-C").arg(proof.path()).args(args));
    // origin
    match git(&["remote", "get-url", "origin"]) {
        Ok(out) if out.status.success() => {
            let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if url.contains("github.com") {
                checks.push(ok(ORIGIN, url));
            } else {
                checks.push(warning(
                    ORIGIN,
                    format!("{url} is not on github.com"),
                    "Paja lands through GitHub pull requests; this is fine only for a GitHub \
                     Enterprise host that `gh` is signed in to",
                ));
            }
        }
        _ => checks.push(failed(
            ORIGIN,
            "this repository has no `origin` remote",
            "add the GitHub repository: `git remote add origin https://github.com/<owner>/<repo>.git`",
        )),
    }
    // gh's view of the repository.
    let gh = crate::gh::program();
    let gh_in_repo = |args: &[&str]| {
        run(crate::platform::command(&gh)
            .current_dir(proof.path())
            .args(args))
        .and_then(|out| {
            if out.status.success() {
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
            } else {
                Err(text(&out))
            }
        })
        .map_err(|err| format!("`{gh} {}` failed: {err}", args.join(" ")))
    };
    let access = GH_ACCESS;
    match gh_in_repo(&["repo", "view", "--json", "viewerPermission"]) {
        Ok(out) => match serde_json::from_str::<Value>(&out)
            .ok()
            .and_then(|v| v["viewerPermission"].as_str().map(str::to_string))
        {
            Some(p) if ["ADMIN", "MAINTAIN", "WRITE"].contains(&p.as_str()) => {
                checks.push(ok(access, format!("your permission is {p}")))
            }
            Some(p) => checks.push(failed(
                access,
                format!("your permission is {p}; Paja pushes branches and merges pull requests"),
                "ask the repository's owner for write access, or sign in to another account with \
                 `gh auth login`",
            )),
            None => checks.push(failed(
                access,
                format!("`{gh} repo view` gave no viewerPermission: {out}"),
                "update the GitHub CLI",
            )),
        },
        Err(err) => checks.push(failed(
            access,
            err,
            "check `gh auth status` and that `origin` is a GitHub repository you can reach",
        )),
    }

    // What `paja run` reads, from the default branch, found as `ahjo::show_on_default_branch`
    // finds it, so a default branch with another name is found too. Resolved once: every file
    // below is read from that one commit, and messages name the branch by its short name.
    let found = match crate::ahjo::default_branch(&proof) {
        Ok(found) => found,
        Err(err) => {
            checks.push(failed(
                DEFAULT_BRANCH,
                format!("{err:#}"),
                "run the command the message names; if git itself failed, run `git fsck` here",
            ));
            return;
        }
    };
    let Some((commit, rev)) = found else {
        checks.push(failed(
            DEFAULT_BRANCH,
            "gh can't name the default branch, and none of origin/HEAD, origin/main or main \
             exists in this checkout",
            "run `git fetch origin`; if the default branch isn't pushed yet, push it \
             (`git push -u origin main`), then run `git remote set-head origin -a`",
        ));
        return;
    };
    // GitHub named the branch, so origin/HEAD went unread: still say when it was moved, since
    // something in this checkout moved it.
    if let Err(err) = crate::ahjo::trusted_origin_head(&proof) {
        checks.push(warning(
            ORIGIN_HEAD,
            format!("{err:#}; Paja reads {rev} instead"),
            "run `git remote set-head origin -a`",
        ));
    }
    // The work label.
    let labels = match show(proof.path(), &commit, jono::LABELS_FILE) {
        Ok(text) => jono::Labels::parse(&text.unwrap_or_default()).map_err(|e| format!("{e:#}")),
        Err(err) => Err(err),
    };
    match labels {
        Err(err) => checks.push(failed(
            WORK_LABEL,
            err,
            format!("fix {} on the default branch", jono::LABELS_FILE),
        )),
        Ok(labels) => {
            let label = labels.work;
            let found =
                gh_in_repo(&["label", "list", "--json", "name", "--limit", "1000"]).map(|out| {
                    serde_json::from_str::<Value>(&out).ok().is_some_and(|v| {
                        v.as_array().is_some_and(|all| {
                            all.iter()
                                .any(|l| l["name"].as_str() == Some(label.as_str()))
                        })
                    })
                });
            match found {
                Ok(true) => checks.push(ok(WORK_LABEL, format!("`{label}` exists"))),
                Ok(false) => checks.push(failed(
                    WORK_LABEL,
                    format!("the repository has no `{label}` label"),
                    format!("run `{gh} label create {label}`"),
                )),
                Err(err) => checks.push(failed(
                    WORK_LABEL,
                    err,
                    "check `gh auth status` and that `origin` is a GitHub repository you can reach",
                )),
            }
        }
    }
    checks.push(vasara::checks(proof.path(), &commit, &rev));
    checks.push(vasara::structure(proof.path(), &commit, &rev));
    // The model per role: a role this Paja doesn't know is skipped on every pass, which only
    // stderr would otherwise say.
    let models_file = crate::mestari::MODELS_FILE;
    match show(proof.path(), &commit, models_file) {
        Ok(None) => checks.push(ok(
            MODELS,
            format!("no {models_file} on {rev}: every role runs on the account's default model"),
        )),
        Ok(Some(text)) => match crate::mestari::Models::parse_on(&text, &rev) {
            Err(err) => checks.push(failed(
                MODELS,
                format!("{err:#}"),
                format!("fix {models_file} on {rev}"),
            )),
            Ok(models) if !models.skipped.is_empty() => checks.push(warning(
                MODELS,
                format!(
                    "{models_file} on {rev} names role(s) this Paja doesn't know, so their lines \
                     are skipped and the roles run on the default model or turn cap: {}",
                    // Quoted and escaped as the run's own warning shows them, so a control
                    // character in the file never reaches the terminal.
                    models
                        .skipped
                        .iter()
                        .map(|role| format!("{role:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                format!(
                    "if a role is new, install the newer Paja; if it is a typo, fix it in \
                     {models_file} on {rev}"
                ),
            )),
            Ok(models) => checks.push(ok(
                MODELS,
                format!(
                    "{} role(s) set in {models_file} on {rev}",
                    models.roles.len()
                ),
            )),
        },
        Err(err) => checks.push(failed(
            MODELS,
            format!("reading {models_file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        )),
    }
    // How much of each agent session a run publishes: a malformed file stops every run.
    let open_file = crate::mestari::OPEN_FILE;
    match show(proof.path(), &commit, open_file) {
        Ok(text) => {
            let missing = text.is_none();
            match crate::mestari::OpenFile::parse_on(&text.unwrap_or_default(), &rev) {
                Err(err) => checks.push(failed(
                    OPEN,
                    format!("{err:#}"),
                    format!(
                        "fix {open_file} on {rev}: one `sessions = summary`, `sessions = full` \
                         or `sessions = off` line, and `record = off` only to publish no run \
                         record"
                    ),
                )),
                Ok(open) if missing => checks.push(ok(
                    OPEN,
                    format!(
                        "no {open_file} on {rev}: sessions = {}, each step's account goes in \
                         the run record, which is published on the item's pull request or issue",
                        open.sessions.as_str()
                    ),
                )),
                Ok(open) => checks.push(ok(
                    OPEN,
                    format!(
                        "{open_file} on {rev}: sessions = {}, record = {}",
                        open.sessions.as_str(),
                        if open.record { "on" } else { "off" }
                    ),
                )),
            }
        }
        Err(err) => checks.push(failed(
            OPEN,
            format!("reading {open_file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        )),
    }
    // CI.
    let ci_file = crate::mestari::CI_FILE;
    let mode = show(proof.path(), &commit, ci_file)
        .map(|t| crate::mestari::parse_ci(&t.unwrap_or_default()));
    let required = || match gh_in_repo(&["workflow", "list"]) {
        Ok(list) if !list.is_empty() => ok(CI, "a GitHub Actions workflow is set up"),
        Ok(_) => failed(
            CI,
            "the repository has no GitHub Actions workflow, so Paja would wait for CI that \
             never comes",
            format!(
                "add a workflow that runs the checks on pull requests, or put `none` in \
                 {ci_file} on the default branch"
            ),
        ),
        Err(err) => failed(
            CI,
            err,
            "check `gh auth status` and that `origin` is a GitHub repository you can reach",
        ),
    };
    checks.push(match mode {
        Err(err) => failed(
            CI,
            format!("reading {ci_file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        ),
        Ok(Ok((crate::mestari::CiMode::None, _))) => ok(CI, format!("{ci_file} says none")),
        Ok(Ok((crate::mestari::CiMode::Required, _))) => required(),
        Ok(Err(why)) => failed(
            CI,
            format!("{ci_file} on {rev} {why}"),
            format!("fix {ci_file} on the default branch"),
        ),
    });
}

fn sandbox(checks: &mut Vec<Check>, unattended: UnattendedHost) {
    use crate::sandbox::Why;
    let var = crate::sandbox::PROGRAM_VAR;
    let choice = crate::sandbox::chosen();
    let said = choice.describe();
    match (&choice.program, choice.why) {
        (Some(program), Why::Detected) => {
            match crate::sandbox::probe_within(program, crate::sandbox::PROBE_LIMIT) {
                Ok(()) => checks.push(ok(SANDBOX, said)),
                Err(cause) => checks.push(failed(
                    SANDBOX,
                    format!("{said}, but {cause}"),
                    crate::sandbox::probe_fix(program),
                )),
            }
        }
        (Some(program), _) => match run(crate::platform::command(program).arg("version")) {
            Ok(out) if out.status.success() => checks.push(ok(SANDBOX, said)),
            // It started but failed: a broken or wrong `sbx` must not look set up.
            Ok(out) => checks.push(failed(
                SANDBOX,
                format!("{var} is {program}, and `{program} version` failed: {}", text(&out)),
                format!("fix or reinstall `sbx` and point {var} at it, or set {var}=off to run without a sandbox"),
            )),
            Err(err) => checks.push(failed(
                SANDBOX,
                format!("{var} is {program}, which did not run: {err}"),
                format!("install `sbx` and point {var} at it, or set {var}=off to run without a sandbox"),
            )),
        },
        (None, Why::NotFound) if crate::sandbox::detected_earlier() => checks.push(failed(
            SANDBOX,
            format!("{said}, though this Paja ran agents in it earlier"),
            crate::sandbox::lost_sbx(),
        )),
        (None, why) => checks.push(on_host(why, unattended)),
    }
}

/// The sandbox check on the host: a warning, since a run the person confirms still starts, that
/// says whether runs nobody confirms are allowed (`unattended`) or will be refused.
fn on_host(why: crate::sandbox::Why, unattended: UnattendedHost) -> Check {
    let var = crate::sandbox::PROGRAM_VAR;
    let said = crate::sandbox::Choice { program: None, why }.describe();
    let said =
        format!("{said}, so agents and checks run as this user, with your files and sign-ins");
    match unattended {
        UnattendedHost::Allow => warning(
            SANDBOX,
            format!("{said}; runs nobody confirms start too, as unattended-host is allow"),
            match why {
                crate::sandbox::Why::Off => {
                    format!("unset {var} to use `sbx` when it is installed (see docs/setup.md)")
                }
                _ => "install `sbx`, which Paja then uses (see docs/setup.md)".to_string(),
            },
        ),
        UnattendedHost::Refuse => warning(
            SANDBOX,
            format!(
                "{said}; runs nobody confirms (--every, --workers, --yes, Paja Desk) will be \
                 refused"
            ),
            crate::sandbox::unattended_host_fix(why),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_home_fix_names_the_account_and_runs_in_any_shell() {
        let dir = r"C:\Users\me\.paja";
        let me = "*S-1-5-21-1-2-3-1001";
        let inherits = windows_home_fix(dir, &format!("{dir} lets another account in"), me);
        assert!(
            inherits.starts_with(
                r#"run `icacls "C:\Users\me\.paja" /grant "*S-1-5-21-1-2-3-1001:(OI)(CI)F"` and then `icacls "C:\Users\me\.paja" /inheritance:r`, then"#
            ),
            "{inherits}"
        );
        assert!(
            inherits.contains("besides you, SYSTEM and Administrators"),
            "{inherits}"
        );
        assert!(inherits.contains("/remove"), "{inherits}");
        // No shell variable: cmd's and PowerShell's would each stay as text in the other.
        assert!(
            !inherits.contains('%') && !inherits.contains('$'),
            "{inherits}"
        );
        let owned = windows_home_fix(dir, "x is owned by another account", me);
        assert!(
            owned.starts_with(
                r#"run `icacls "C:\Users\me\.paja" /setowner "*S-1-5-21-1-2-3-1001"`, then `icacls"#
            ),
            "{owned}"
        );
        assert!(owned.ends_with("/inheritance:r`"), "{owned}");
        // A path one shell would read says which shell to use.
        let fix = |dir: &str| windows_home_fix(dir, "x lets every account in", me);
        assert!(
            fix(r"D:\$work\paja").ends_with("PowerShell reads the `$` or backtick in the path)")
        );
        assert!(fix(r"D:\100%\paja").ends_with("cmd reads the `%` in the path)"));
        assert!(fix(r"D:\$a%\paja").contains("single quotes"));
        assert!(fix(dir).ends_with("/inheritance:r`"));
    }

    fn rounds(steps: &[serde_json::Value]) -> Vec<crate::events::Event> {
        steps
            .iter()
            .enumerate()
            .map(|(i, step)| crate::events::Event {
                v: 1,
                seq: i as u64 + 1,
                ts_ms: 0,
                kind: crate::mestari::EV_ROUND.to_string(),
                data: serde_json::json!({ "steps": [step] }),
            })
            .collect()
    }

    #[test]
    fn the_usage_window_check_reads_the_latest_five_steps_that_ran() {
        let windowed = serde_json::json!({"step": "build", "session_id": "s",
            "window_status": "allowed", "window_used_percent": 40.0});
        let bare = serde_json::json!({"step": "build", "session_id": "s"});
        let unstarted = serde_json::json!({"step": "build"});
        let check = |steps: &[serde_json::Value]| usage_window(&rounds(steps), "claude", true);
        assert_eq!(check(&[]).status, Status::Ok);
        assert_eq!(check(std::slice::from_ref(&unstarted)).status, Status::Ok);
        // A window four steps back is among the latest five.
        let mut steps = vec![windowed.clone()];
        steps.extend(std::iter::repeat_n(bare.clone(), 4));
        let ok = check(&steps);
        assert_eq!(ok.status, Status::Ok);
        assert!(ok.detail.contains("had allowed, 40% used"), "{}", ok.detail);
        // Steps that never ran a session don't push it out.
        steps.extend(std::iter::repeat_n(unstarted, 3));
        assert_eq!(check(&steps).status, Status::Ok);
        // Five steps since it, none with a window: a warning that names the configured claude.
        steps.push(bare);
        let warned = usage_window(&rounds(&steps), "my-claude", true);
        assert_eq!(warned.status, Status::Warning);
        assert!(
            warned.detail.contains("latest 5 agent steps"),
            "{}",
            warned.detail
        );
        let fix = warned.fix.unwrap();
        assert!(
            fix.contains("`my-claude update`") && fix.contains(ISSUES_URL),
            "{fix}"
        );
        // An account with no window is never warned.
        assert_eq!(
            usage_window(&rounds(&steps), "claude", false).status,
            Status::Ok
        );
    }

    #[test]
    fn only_a_subscription_has_a_usage_window() {
        assert!(has_window(
            r#"{"authMethod": "oauth_token", "apiProvider": "firstParty"}"#
        ));
        assert!(has_window(r#"{"loggedIn": true}"#));
        assert!(has_window("Logged in"));
        assert!(!has_window(
            r#"{"authMethod": "api_key", "apiProvider": "firstParty"}"#
        ));
        assert!(!has_window(
            r#"{"authMethod": "oauth_token", "apiProvider": "bedrock"}"#
        ));
    }

    #[test]
    fn versions_of_different_lengths_compare_by_their_numbers() {
        assert!(!older(&[2, 0], &[2, 0, 0]));
        assert!(!older(&[2, 0, 0], &[2, 0]));
        assert!(older(&[2, 0], &[2, 0, 1]));
        assert!(older(&[1, 9, 9], &[2, 0]));
        assert!(!older(&[2, 1], &[2, 0, 9]));
    }
}
