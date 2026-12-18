//! Runs Paja Desk starts: the installed `paja` binary as a child process (`paja run --once
//! --yes` or `paja run --every <check-every>`) in the repository's checkout, so a run is exactly the CLI's,
//! with its own lock and hook. Desk stops one with `--stop-on-stdin`'s `stop` and `stop now`
//! lines, the same as the first and second Ctrl-C. The run's stdout and stderr go to a file in
//! the home (`desk/<owner>@<name>.log`), so a run that is left going when Desk closes has
//! somewhere to write.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use paja::home::Home;
use paja::jono::{self, Status};
use serde_json::{json, Value};

/// How long "Stop now" waits for `paja` to end its agents before Desk itself ends `paja` and
/// everything it started.
pub const STOP_NOW_GRACE: Duration = Duration::from_secs(15);
/// How much of a run's output Desk shows.
const OUTPUT_LINES: usize = 200;

struct DeskRun {
    child: Child,
    stdin: Option<ChildStdin>,
    every: bool,
    workers: Option<u32>,
    started_ms: u64,
    /// The stop Desk sent it, if any, so the window can say it is stopping after a reload.
    stopping: Option<Stop>,
}

/// A stop Desk sent a run: after the step in flight, or now. `Now` outranks `AfterStep`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Stop {
    AfterStep,
    Now,
}

impl Stop {
    /// Its name in [`Launcher::status`]'s `stopping`.
    fn word(self) -> &'static str {
        match self {
            Stop::AfterStep => "after_step",
            Stop::Now => "now",
        }
    }
}

/// The runs this Desk started, by repository (`owner/name`). Clones share them.
#[derive(Clone)]
pub struct Launcher {
    program: PathBuf,
    runs: Arc<Mutex<HashMap<String, DeskRun>>>,
    /// [`STOP_NOW_GRACE`], shorter in tests.
    grace: Duration,
}

impl Launcher {
    /// A launcher that starts `program` (the installed `paja`).
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            runs: Arc::new(Mutex::new(HashMap::new())),
            grace: STOP_NOW_GRACE,
        }
    }

    /// Start `paja run` for `repo` in `checkout`: one item, or `every` to keep going, with
    /// `workers` as a factory of that many workers. Refused while a run or factory of `repo` is
    /// going, from Desk or a terminal.
    pub fn start(
        &self,
        home: &Home,
        repo: &str,
        checkout: &Path,
        every: bool,
        workers: Option<u32>,
    ) -> Result<Value> {
        if workers.is_some() && !every {
            bail!("a factory keeps running: start it with every");
        }
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        if runs.get_mut(repo).is_some_and(|run| alive(&mut run.child)) {
            bail!("Paja is already running {repo}; stop that run first");
        }
        if paja::mestari::pool::status(home, repo)?.state == "running" {
            bail!(
                "a factory is already running for {repo} (started from a terminal or another \
                 Paja window); change its workers with the worker count, or stop it there first"
            );
        }
        if home.repo_run_held(repo)? {
            bail!(
                "a paja run is already going for {repo} (started from a terminal or another \
                 Paja window, maybe between items); stop it there first"
            );
        }
        if let Some(number) = running_item(home, repo)? {
            bail!(
                "a paja run is already working on {repo}#{number} (started from a terminal or \
                 another Paja window); stop it there first"
            );
        }
        let log = log_path(home, repo);
        if let Some(dir) = log.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let out =
            std::fs::File::create(&log).with_context(|| format!("creating {}", log.display()))?;
        let mut cmd = paja::platform::command(&self.program);
        paja::platform::no_console(&mut cmd)
            .current_dir(checkout)
            .env("PAJA_HOME", home.root())
            .args(["--json", "run", "--stop-on-stdin"])
            .stdin(Stdio::piped())
            .stdout(out.try_clone()?)
            .stderr(out);
        if every {
            // How often it checks for work while the queue is empty: the `check-every`
            // setting, 5 minutes by default.
            let minutes = paja::settings::Settings::read(home)?.check_every();
            cmd.args(["--every", &minutes.to_string()]);
            if let Some(n) = workers {
                cmd.args(["--workers", &n.to_string()]);
            }
        } else {
            cmd.args(["--once", "--yes"]);
        }
        let mut child = spawn_retrying_busy(&mut cmd).with_context(|| {
            format!(
                "starting {} (install paja, or reinstall the Paja app, whose installer includes it)",
                self.program.display()
            )
        })?;
        let stdin = child.stdin.take();
        runs.insert(
            repo.to_string(),
            DeskRun {
                child,
                stdin,
                every,
                workers,
                started_ms: now_ms(),
                stopping: None,
            },
        );
        drop(runs);
        Ok(self.status(home, repo))
    }

    /// Ask Desk's run of `repo` to stop: after the step in flight, or `now` (it ends its agents
    /// and checks; if it is still going after a grace period, Desk ends it and everything it
    /// started).
    pub fn stop(&self, repo: &str, now: bool) -> Result<()> {
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        let Some(run) = runs.get_mut(repo) else {
            bail!("Paja isn't running {repo}; a run started in a terminal stops with Ctrl-C there");
        };
        if !alive(&mut run.child) {
            bail!("Paja's run of {repo} has already ended");
        }
        let line = if now { "stop now\n" } else { "stop\n" };
        let sent = run
            .stdin
            .as_mut()
            .context("the run's stdin is closed")
            .and_then(|stdin| {
                stdin.write_all(line.as_bytes())?;
                stdin.flush()?;
                Ok(())
            });
        if sent.is_ok() {
            let stop = if now { Stop::Now } else { Stop::AfterStep };
            run.stopping = run.stopping.max(Some(stop));
        }
        if now {
            // `paja` ends its children itself; this only ends a `paja` that is stuck.
            let pid = run.child.id();
            drop(runs);
            self.end_later(repo.to_string(), pid);
        }
        sent.with_context(|| format!("telling the run of {repo} to stop"))
    }

    /// Tell every run Desk started to stop now, and wait for them to end, up to `grace`; a
    /// `paja` still going then is ended with everything it started. For closing Desk, which
    /// takes [`Self::end_later`]'s timers with it.
    pub fn stop_all_now(&self, grace: Duration) {
        for repo in self.running() {
            let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(stdin) = runs.get_mut(&repo).and_then(|run| run.stdin.as_mut()) {
                let _ = stdin.write_all(b"stop now\n").and_then(|()| stdin.flush());
            }
        }
        let deadline = std::time::Instant::now() + grace;
        while !self.running().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        for run in runs.values_mut() {
            // Under the lock, so nothing else reaps it first and its pid stays its own.
            if alive(&mut run.child) {
                paja::platform::kill_with_descendants(&mut run.child);
            }
        }
    }

    /// End `paja` (process `pid`) for `repo`, with everything it started, if it is still going
    /// after the grace period.
    fn end_later(&self, repo: String, pid: u32) {
        let runs = Arc::clone(&self.runs);
        let grace = self.grace;
        std::thread::spawn(move || {
            std::thread::sleep(grace);
            let mut runs = runs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(run) = runs.get_mut(&repo) {
                // Under the lock, so nothing else reaps it first and its pid stays its own.
                if run.child.id() == pid && alive(&mut run.child) {
                    paja::platform::kill_with_descendants(&mut run.child);
                }
            }
        });
    }

    /// Whether Desk's run of `repo` is still going.
    pub fn is_running(&self, repo: &str) -> bool {
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        runs.get_mut(repo).is_some_and(|run| alive(&mut run.child))
    }

    /// The repositories Desk is running.
    pub fn running(&self) -> Vec<String> {
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        let mut names: Vec<String> = runs
            .iter_mut()
            .filter_map(|(repo, run)| alive(&mut run.child).then(|| repo.clone()))
            .collect();
        names.sort();
        names
    }

    /// Where runs of `repo` stand, for the window: `{"repo", "desk", "every", "workers",
    /// "started_ms", "stopping", "terminal", "output"}`. `desk` says Desk's own run is going;
    /// `stopping` is the stop Desk sent it (`after_step` or `now`; null when none, or once it
    /// ended); `terminal` names an item a run Desk didn't start is working on; `output` is the
    /// end of Desk's last run's output.
    pub fn status(&self, home: &Home, repo: &str) -> Value {
        let mut runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        let mine = runs
            .get_mut(repo)
            .map(|run| (alive(&mut run.child), run.every, run.started_ms));
        let workers = runs.get(repo).and_then(|run| run.workers);
        let desk = mine.is_some_and(|(alive, _, _)| alive);
        let stopping = runs
            .get(repo)
            .and_then(|run| run.stopping)
            .filter(|_| desk)
            .map(Stop::word);
        drop(runs);
        let terminal = if desk {
            None
        } else {
            running_item(home, repo).ok().flatten()
        };
        json!({
            "repo": repo,
            "desk": desk,
            "every": mine.map(|(_, every, _)| every),
            "workers": workers,
            "started_ms": mine.map(|(_, _, started)| started),
            "stopping": stopping,
            "terminal": terminal,
            "output": tail(&log_path(home, repo), OUTPUT_LINES),
        })
    }
}

/// Whether `child` is still running; a child that can't be asked counts as ended.
fn alive(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// An active item of `repo` that a live `paja run` holds, if any. Like the run view, it probes
/// each item's run lock under the home lock, so a run claiming an item never meets the probe.
pub fn running_item(home: &Home, repo: &str) -> Result<Option<u64>> {
    let events = home.events().read_all()?;
    let items = jono::replay_repo(&events, repo)?;
    for item in items.values().filter(|i| i.status == Status::Active) {
        let _home = home.lock()?;
        if home.try_run_lock(repo, item.number)?.is_none() {
            return Ok(Some(item.number));
        }
    }
    Ok(None)
}

/// The file Desk's runs of `repo` write their output to.
pub fn log_path(home: &Home, repo: &str) -> PathBuf {
    home.root()
        .join("desk")
        .join(format!("{}.log", repo.replace('/', "@")))
}

/// The last `lines` lines of `path`, or "" when it can't be read.
fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How many times, and how far apart, `spawn_retrying_busy` tries again: about a second in all.
/// `start` holds the runs lock while it waits, so this stays short.
const BUSY_RETRIES: u32 = 20;
const BUSY_WAIT: Duration = Duration::from_millis(50);

/// Start `cmd`, trying again for a moment while its program is busy being written. On Unix, a
/// program file another process still holds open for writing can't be started (`ETXTBSY`): a
/// program being replaced as it is started (an update of Paja), or a child that another thread
/// forked in the instant a file was being written and that hasn't started its own program yet.
fn spawn_retrying_busy(cmd: &mut Command) -> std::io::Result<Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(err)
                if err.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < BUSY_RETRIES =>
            {
                tries += 1;
                std::thread::sleep(BUSY_WAIT);
            }
            other => return other,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A fake `paja`: logs its arguments and working directory, then waits for a `stop` line on
    /// stdin and exits, as `paja run --stop-on-stdin` stops after its step.
    fn fake_paja(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("paja");
        std::fs::write(
            &path,
            "#!/bin/sh\necho \"args: $*\"\necho \"in: $(pwd)\"\n\
             while read -r line; do\n  echo \"got: $line\"\n  \
             case \"$line\" in stop*) exit 0 ;; esac\ndone\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let started = std::time::Instant::now();
        while !done() {
            assert!(started.elapsed().as_secs() < 10, "{what} never happened");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_run_starts_refuses_a_second_and_stops_after_its_step() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let launcher = Launcher::new(fake_paja(dir.path()));

        let started = launcher
            .start(&home, "acme/app", &checkout, false, None)
            .unwrap();
        assert_eq!(started["desk"], true, "{started}");
        assert_eq!(started["every"], false, "{started}");
        assert_eq!(launcher.running(), ["acme/app"]);
        // A second run of the same repository is refused while the first is going.
        let again = launcher
            .start(&home, "acme/app", &checkout, true, None)
            .unwrap_err();
        assert!(
            format!("{again:#}").contains("already running acme/app"),
            "{again:#}"
        );

        launcher.stop("acme/app", false).unwrap();
        wait_until("the run ending", || !launcher.is_running("acme/app"));
        let status = launcher.status(&home, "acme/app");
        assert_eq!(status["desk"], false, "{status}");
        let output = status["output"].as_str().unwrap();
        assert!(
            output.contains("args: --json run --stop-on-stdin --once --yes"),
            "{output}"
        );
        assert!(
            output.contains(&format!("in: {}", checkout.display())),
            "{output}"
        );
        assert!(output.contains("got: stop"), "{output}");
        // Once it ended, Desk can start the repository again, this time to keep running.
        let looping = launcher
            .start(&home, "acme/app", &checkout, true, None)
            .unwrap();
        assert_eq!(looping["every"], true, "{looping}");
        launcher.stop("acme/app", true).unwrap();
        wait_until("the loop ending", || !launcher.is_running("acme/app"));
        let output = launcher.status(&home, "acme/app")["output"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(output.contains("--every 5"), "{output}");
        assert!(output.contains("got: stop now"), "{output}");
        assert!(launcher.stop("acme/app", false).is_err());
    }

    /// A `paja` that starts an agent in a process group of its own (bash's `set -m` makes one
    /// even without a terminal, as `paja` does), says when it is up, reads stop lines and never
    /// ends. Returns its path.
    fn stuck_paja(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let stuck = dir.join("stuck");
        std::fs::write(
            &stuck,
            "#!/usr/bin/env bash\nset -m\nsleep 60 &\necho $! > \"$0.agent\"\nset +m\n\
             touch \"$0.up\"\nwhile read -r line; do echo \"got: $line\"; done\nsleep 60\n",
        )
        .unwrap();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
        stuck
    }

    /// `ps`'s `field` for process `pid`, empty once it is gone.
    fn ps(field: &str, pid: &str) -> String {
        let out = Command::new("ps")
            .args(["-o", &format!("{field}="), "-p", pid])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Wait for the agent of the [`stuck_paja`] in `dir`, which was in a process group of its
    /// own, to end (or be left only as a zombie).
    fn wait_for_end_of_agent(dir: &Path) {
        let agent = std::fs::read_to_string(dir.join("stuck.agent")).unwrap();
        let agent = agent.trim();
        let waited = std::time::Instant::now();
        loop {
            let stat = ps("stat", agent);
            if stat.is_empty() || stat.starts_with('Z') {
                return;
            }
            assert!(
                waited.elapsed() < Duration::from_secs(10),
                "the stuck run's agent {agent} was left running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait until the [`stuck_paja`] in `dir` is reading, and check that its agent is in a
    /// process group of its own, so the test can't quietly lose that case.
    fn wait_until_up(dir: &Path, launcher: &Launcher, repo: &str) {
        wait_until("the stuck run starting", || dir.join("stuck.up").exists());
        let agent = std::fs::read_to_string(dir.join("stuck.agent")).unwrap();
        let pid = launcher.runs.lock().unwrap()[repo].child.id().to_string();
        assert_ne!(
            ps("pgid", agent.trim()),
            ps("pgid", &pid),
            "agent shares paja's group"
        );
    }

    #[test]
    fn stop_now_ends_a_stuck_run_and_its_agent_after_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let stuck = stuck_paja(dir.path());
        let mut launcher = Launcher::new(stuck);
        launcher.grace = Duration::from_millis(500);
        launcher
            .start(&home, "acme/lib", &checkout, false, None)
            .unwrap();
        wait_until_up(dir.path(), &launcher, "acme/lib");
        let stopping = || launcher.status(&home, "acme/lib")["stopping"].clone();
        assert_eq!(stopping(), Value::Null, "no stop asked yet");
        launcher.stop("acme/lib", false).unwrap();
        assert_eq!(stopping(), "after_step");
        launcher.stop("acme/lib", true).unwrap();
        assert_eq!(
            stopping(),
            "now",
            "Stop now outranks the stop after this step"
        );
        wait_until("the stuck run ending", || !launcher.is_running("acme/lib"));
        assert_eq!(stopping(), Value::Null, "a run that ended stops no more");
        wait_for_end_of_agent(dir.path());
    }

    #[test]
    fn a_program_held_open_for_writing_starts_once_it_is_let_go() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("busy");
        std::fs::write(&program, "#!/bin/sh\necho started\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Held open for writing, as a child another thread forked mid-write holds it: Linux
        // refuses to start it until the last writer lets go.
        let writer = std::fs::OpenOptions::new()
            .append(true)
            .open(&program)
            .unwrap();
        let busy = Command::new(&program).output().unwrap_err();
        assert_eq!(
            busy.kind(),
            std::io::ErrorKind::ExecutableFileBusy,
            "{busy}"
        );
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(writer);
        });
        let mut cmd = Command::new(&program);
        cmd.stdout(Stdio::piped());
        let out = spawn_retrying_busy(&mut cmd)
            .unwrap()
            .wait_with_output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "started\n");
        let_go.join().unwrap();
    }

    #[test]
    fn closing_stops_every_run_and_ends_one_that_is_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let stuck = stuck_paja(dir.path());
        let fine = Launcher::new(fake_paja(dir.path()));
        fine.start(&home, "acme/app", &checkout, false, None)
            .unwrap();
        let started = std::time::Instant::now();
        fine.stop_all_now(Duration::from_secs(10));
        // The run that stops on `stop now` isn't waited on for the whole grace period.
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(fine.running().is_empty());

        let stuck = Launcher::new(stuck);
        stuck
            .start(&home, "acme/lib", &checkout, false, None)
            .unwrap();
        // Stop it only once it is reading, and give it time to echo the line on a slow machine.
        wait_until_up(dir.path(), &stuck, "acme/lib");
        stuck.stop_all_now(Duration::from_secs(2));
        assert!(stuck.running().is_empty());
        let output = stuck.status(&home, "acme/lib")["output"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(output.contains("got: stop now"), "{output}");
        // Its agent, in a group of its own, is ended with it.
        wait_for_end_of_agent(dir.path());
    }

    #[test]
    fn a_factory_starts_with_its_workers_and_one_elsewhere_blocks_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        let launcher = Launcher::new(fake_paja(dir.path()));
        assert!(launcher
            .start(&home, "acme/app", &checkout, false, Some(2))
            .is_err());
        // The `check-every` setting is how often it checks for work.
        paja::settings::set(&home, "check-every", Some("15")).unwrap();
        let started = launcher
            .start(&home, "acme/app", &checkout, true, Some(3))
            .unwrap();
        assert_eq!(started["workers"], 3, "{started}");
        launcher.stop("acme/app", false).unwrap();
        wait_until("the factory ending", || !launcher.is_running("acme/app"));
        let output = launcher.status(&home, "acme/app")["output"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(output.contains("--every 15 --workers 3"), "{output}");
        // A factory a terminal started holds the pool lock and recorded its start.
        {
            let lock = home.lock().unwrap();
            home.events()
                .append(
                    &lock,
                    paja::mestari::pool::EV_POOL_STARTED,
                    json!({"repo": "acme/app", "workers": 2}),
                )
                .unwrap();
        }
        let held = home.try_pool_lock("acme/app").unwrap().unwrap();
        let refused = launcher
            .start(&home, "acme/app", &checkout, true, Some(2))
            .unwrap_err();
        assert!(
            format!("{refused:#}").contains("factory is already running"),
            "{refused:#}"
        );
        drop(held);
    }

    #[test]
    fn a_run_between_items_blocks_a_desk_run() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        // No item is active and no item's run lock is held: only the repository's marker.
        let marker = home.hold_repo_run("acme/app").unwrap();
        let launcher = Launcher::new(fake_paja(dir.path()));
        let refused = launcher
            .start(&home, "acme/app", &checkout, false, None)
            .unwrap_err();
        assert!(format!("{refused:#}").contains("acme/app"), "{refused:#}");
        drop(marker);
        // Another test's child forked in the instant before the drop (or while a probe held the
        // lock) shares it until it execs, so a start may be refused for a moment longer.
        wait_until("a start after the marker was let go", || {
            launcher
                .start(&home, "acme/app", &checkout, false, None)
                .is_ok()
        });
        launcher.stop("acme/app", false).unwrap();
        wait_until("the run ending", || !launcher.is_running("acme/app"));
    }

    #[test]
    fn a_run_started_elsewhere_blocks_a_desk_run() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let checkout = dir.path().join("app");
        std::fs::create_dir_all(&checkout).unwrap();
        {
            let lock = home.lock().unwrap();
            let log = home.events();
            log.append(
                &lock,
                jono::EV_IMPORTED,
                json!({"repo": "acme/app", "number": 4, "title": "t", "body": "", "url": "u"}),
            )
            .unwrap();
            log.append(
                &lock,
                jono::EV_STATUS,
                json!({"repo": "acme/app", "number": 4, "status": "active", "note": null}),
            )
            .unwrap();
        }
        // A terminal's `paja run` holds the item's run lock.
        let held = home.try_run_lock("acme/app", 4).unwrap().unwrap();
        let launcher = Launcher::new(fake_paja(dir.path()));
        assert_eq!(launcher.status(&home, "acme/app")["terminal"], 4);
        let refused = launcher
            .start(&home, "acme/app", &checkout, false, None)
            .unwrap_err();
        assert!(format!("{refused:#}").contains("acme/app#4"), "{refused:#}");
        drop(held);
        // Another test's child forked in the instant before the drop shares the lock until it
        // execs, so the lock may be let go a moment later.
        wait_until("the terminal run's lock being let go", || {
            launcher.status(&home, "acme/app")["terminal"] == Value::Null
        });
        launcher
            .start(&home, "acme/app", &checkout, false, None)
            .unwrap();
        launcher.stop("acme/app", false).unwrap();
        wait_until("the run ending", || !launcher.is_running("acme/app"));
    }
}
