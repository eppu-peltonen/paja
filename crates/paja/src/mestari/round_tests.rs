//! Whole rounds of an item's run in memory: the branch is an in-memory one ([`FakeVcs`]), the
//! agent is scripted, and the checks and GitHub are a [`Bench`] that starts nothing. The
//! environment's worktree doesn't exist, so a step that reached for git or any other program
//! would fail the test. What Vasara's checks do in a round is tested in `round_tests/vasara.rs`.

mod disk;
mod vasara;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;

use anyhow::Result;
use serde_json::{json, Value};

use super::checks::Failed;
use super::land::Landing;
use super::resume::{resume, resume_point};
use super::session::scripted::Scripted;
use super::session::{Agent, Answer, Ended, Request};
use super::vcs::fake::FakeVcs;
use super::vcs::Vcs;
use super::world::{ToLand, World};
use super::{
    run_rounds, Allowed, CiMode, Config, Gate, ItemRun, Models, RepoSettings, RunReport, Scene,
    Sessions, Unrecorded, EV_CHECKED, EV_ROUND, EV_STARTED,
};
use crate::ahjo::Env;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::run::StepUsage;

/// The default branch's commit the item's branch starts from.
const BASE: &str = "b0";

fn item() -> WorkItem {
    WorkItem {
        repo: "acme/app".into(),
        number: 9,
        title: "Parse the config".into(),
        body: "Parse it.".into(),
        url: String::new(),
        open: true,
        status: crate::jono::Status::Active,
        note: None,
        usage: None,
        answers: Vec::new(),
        waiting_on: Vec::new(),
        waiting_on_person: Vec::new(),
        priority: Default::default(),
        claim: None,
        brief: None,
        talk: Vec::new(),
    }
}

fn env() -> Env {
    Env {
        name: "acme-9".to_string(),
        repo: "repo".into(),
        path: "no-such-worktree".into(),
        branch: "paja/acme-9".to_string(),
        base_commit: BASE.to_string(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    }
}

/// The default branch's configuration: one check, no structure rules, no CI.
fn config() -> Config {
    Config {
        ci: CiMode::None,
        ci_wait: 1,
        checks: vec!["cargo test".to_string()],
        structure: Vec::new(),
        structure_file: ".paja/structure".into(),
        high_risk: Vec::new(),
        boundary: Vec::new(),
        models: Models::default(),
        commands: crate::hook::Commands {
            builder: Vec::new(),
            reviewer: Vec::new(),
        },
        target: RepoSettings {
            branch: "main".to_string(),
            squash: true,
            merge_commit: false,
            rebase: false,
        },
        open: Sessions::Summary,
    }
}

/// What a session does to the branch while it runs, besides answering.
enum Work {
    /// The builder commits a change to these paths.
    Commit(&'static [&'static str]),
    /// The builder commits these files, each a path and how many lines it has now.
    Sized(&'static [(&'static str, usize)]),
    /// The builder finishes the merge under way.
    Resolve,
    /// The default branch moves on to a tip that conflicts on these files.
    Moves(&'static str, &'static [&'static str]),
}

/// The scripted agent, with what each session does to the fake branch, in order.
struct Working<'a> {
    agent: Scripted,
    vcs: &'a FakeVcs,
    work: RefCell<VecDeque<Option<Work>>>,
}

impl<'a> Working<'a> {
    fn new(vcs: &'a FakeVcs, sessions: Vec<(Answer, Option<Work>)>) -> Self {
        let (answers, work): (Vec<Answer>, VecDeque<Option<Work>>) = sessions.into_iter().unzip();
        Working {
            agent: Scripted::new(answers),
            vcs,
            work: RefCell::new(work),
        }
    }
}

impl Agent for Working<'_> {
    fn run(&self, request: &Request) -> Result<Answer> {
        match self.work.borrow_mut().pop_front().flatten() {
            Some(Work::Commit(paths)) => {
                self.vcs.commit(paths);
            }
            Some(Work::Sized(files)) => {
                self.vcs.commit_sized(files);
            }
            Some(Work::Resolve) => self.vcs.resolve(),
            Some(Work::Moves(tip, conflicts)) => self.vcs.move_default_branch(tip, conflicts),
            None => {}
        }
        self.agent.run(request)
    }
}

/// Vasara's checks and GitHub, in memory: each run of the checks takes the next outcome, None
/// for a pass or the command that fails and what it printed (a pass once they run out, or when
/// the run wasn't handed that command), and a landing pushes the commit and merges it.
#[derive(Default)]
struct Bench<'a> {
    failures: RefCell<VecDeque<Option<(&'static str, &'static str)>>>,
    /// The branch a run of the checks that fails leaves a stray file in, when it does.
    strays_in: Option<&'a FakeVcs>,
    checks_run: Cell<usize>,
    /// The commands handed to the checks, every run's in turn.
    commands: RefCell<Vec<String>>,
    claims_renewed: Cell<usize>,
    landed: RefCell<Vec<String>>,
    /// How many landings in a row find CI late, before one lands.
    late: Cell<usize>,
    /// How many times the issue was read again to see it is still the run's work.
    still_asked: Cell<usize>,
    /// After how many of those reads the issue is no longer the work the run started from;
    /// never when None.
    changes_after: Cell<Option<usize>>,
    /// The sandbox's free space in bytes, when the bench has a disk; a prune sets it to
    /// `pruned_to` when that is given.
    free: Cell<Option<u64>>,
    pruned_to: Cell<Option<u64>>,
    prunes: Cell<usize>,
    /// How many times the disk's largest directories were measured ([`World::disk`]).
    disk_reads: Cell<usize>,
    /// How long the run waited for space, in all.
    waited: Cell<std::time::Duration>,
}

impl World for Bench<'_> {
    fn run_checks(&self, _dir: &Path, checks: &[String]) -> Result<Option<Failed>> {
        self.commands.borrow_mut().extend_from_slice(checks);
        self.checks_run.set(self.checks_run.get() + 1);
        let fails = self.failures.borrow_mut().pop_front().flatten();
        let failed = fails.and_then(|(command, printed)| {
            let at = checks.iter().position(|c| c == command)?;
            let (command, printed) = (command.to_string(), printed.to_string());
            Some(Failed {
                at,
                command,
                printed,
            })
        });
        if let (Some(_), Some(vcs)) = (&failed, self.strays_in) {
            vcs.write("stray.txt");
        }
        Ok(failed)
    }

    fn renew_claim(&self, _home: &Home, _repo: &Path, _number: u64) -> Result<()> {
        self.claims_renewed.set(self.claims_renewed.get() + 1);
        Ok(())
    }

    fn still_work(&self, _home: &Home, _repo: &Path, item: &WorkItem) -> Result<()> {
        let asked = self.still_asked.get();
        self.still_asked.set(asked + 1);
        if self.changes_after.get().is_some_and(|after| asked >= after) {
            anyhow::bail!("issue #{}'s title or text changed", item.number);
        }
        Ok(())
    }

    fn land(&self, scene: &Scene, vcs: &dyn Vcs, change: &ToLand) -> Result<Landing> {
        vcs.push(
            change.judged,
            &format!("refs/heads/{}", scene.env.branch),
            "",
        )?;
        if self.late.get() > 0 {
            self.late.set(self.late.get() - 1);
            return Ok(Landing::Late("no CI checks appeared".into()));
        }
        self.landed.borrow_mut().push(change.judged.to_string());
        Ok(Landing::Done(RunReport::Landed {
            number: scene.item.number,
            pr: "https://github.com/acme/app/pull/1".to_string(),
            rounds: change.rounds,
        }))
    }

    fn disk(&self) -> Option<crate::sandbox::Disk> {
        self.disk_reads.set(self.disk_reads.get() + 1);
        let free = self.free.get()?;
        let largest = vec![("/home/agent/.cache/paja-target/w-1".to_string(), free * 4)];
        Some(crate::sandbox::Disk { free, largest })
    }

    fn free_space(&self) -> Option<u64> {
        self.free.get()
    }

    fn prune(&self) {
        self.prunes.set(self.prunes.get() + 1);
        if let Some(free) = self.pruned_to.get() {
            self.free.set(Some(free));
        }
    }

    fn wait(&self, time: std::time::Duration) -> Result<()> {
        self.waited.set(self.waited.get() + time);
        Ok(())
    }
}

/// A finished session that said `text` and spent `cost` in `session`.
fn finished(session: &str, cost: f64, text: &str) -> Answer {
    Answer::new(Ended::Finished, text).with_spent(StepUsage {
        session_id: Some(session.to_string()),
        cost_usd: Some(cost),
        ..StepUsage::default()
    })
}

/// A reviewer's verdict that the change lands.
fn lands(session: &str) -> Answer {
    finished(session, 0.1, "").with_output(json!({"verdict": "land", "summary": "Good."}))
}

/// The factory's home for one test, and what the run is of.
struct Table {
    _dir: tempfile::TempDir,
    home: Home,
    env: Env,
    item: WorkItem,
    /// The default branch's configuration the run reads; [`config`] unless a test changes it.
    config: Config,
}

fn table() -> Table {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    Table {
        _dir: dir,
        home,
        env: env(),
        item: item(),
        config: config(),
    }
}

impl Table {
    /// Run the item's rounds on `agent`, `vcs` and `bench`; `resumed`: an earlier run left it
    /// active, with its environment kept.
    fn run(
        &self,
        agent: &dyn Agent,
        vcs: &dyn Vcs,
        bench: &Bench,
        resumed: bool,
    ) -> Result<RunReport> {
        let config = &self.config;
        let gate = Gate {
            checks: &config.checks,
            structure: &config.structure,
            structure_file: &config.structure_file,
            branch: &config.target.branch,
        };
        let to_build = Allowed {
            programs: &config.commands.builder,
            gate: &gate,
        };
        let to_review = Allowed {
            programs: &config.commands.reviewer,
            gate: &gate,
        };
        let ctx = ItemRun {
            home: &self.home,
            repo: Path::new("repo"),
            env: &self.env,
            item: &self.item,
            config,
            gate: &gate,
            to_build: &to_build,
            to_review: &to_review,
            agent,
            vcs,
            world: bench,
            kept: resumed,
            resumed,
        };
        let events = self.home.events().read_all()?;
        let point = resumed.then(|| resume_point(&events, &self.item.repo, self.item.number));
        let state = resume(point, &ctx, BASE, None)?;
        run_rounds(&ctx, state, &mut Unrecorded::default())
    }

    /// The data of every event of `kind`, oldest first.
    fn events(&self, kind: &str) -> Vec<Value> {
        let events = self.home.events().read_all().unwrap();
        events
            .into_iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.data)
            .collect()
    }

    fn append(&self, kind: &str, data: Value) {
        let lock = self.home.lock().unwrap();
        self.home.events().append(&lock, kind, data).unwrap();
    }
}

fn landed_in(report: &RunReport) -> u32 {
    match report {
        RunReport::Landed { rounds, .. } => *rounds,
        other => panic!("the change didn't land: {other:?}"),
    }
}
#[test]
fn an_issue_that_is_no_longer_the_runs_work_stops_it_before_the_builder() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(&vcs, Vec::new());
    let bench = Bench::default();
    bench.changes_after.set(Some(0));
    let err = table.run(&agent, &vcs, &bench, false).unwrap_err();
    assert!(
        format!("{err:#}").contains("#9's title or text changed"),
        "{err:#}"
    );
    // No agent ran, and nothing was pushed or landed.
    assert!(agent.agent.asked().is_empty());
    assert!(vcs.pushed().is_empty());
    assert!(bench.landed.borrow().is_empty());
}

#[test]
fn an_issue_that_changes_while_the_change_is_reviewed_stops_it_before_landing() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Commit(&["src/config.rs"])),
            ),
            (lands("r-1"), None),
        ],
    );
    let bench = Bench::default();
    // The read before the build finds the issue as it was; the one before landing doesn't.
    bench.changes_after.set(Some(1));
    let err = table.run(&agent, &vcs, &bench, false).unwrap_err();
    assert!(format!("{err:#}").contains("changed"), "{err:#}");
    assert_eq!(bench.still_asked.get(), 2);
    assert!(vcs.pushed().is_empty());
    assert!(bench.landed.borrow().is_empty());
}

#[test]
fn a_conflict_with_the_default_branch_at_the_turn_to_land_goes_back_to_the_builder() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Commit(&["src/config.rs"])),
            ),
            // While the review runs, main moves on with a change to the same file.
            (lands("r-1"), Some(Work::Moves("b1", &["src/config.rs"]))),
            (finished("s-1", 1.2, "Merged main in."), Some(Work::Resolve)),
            (lands("r-2"), None),
        ],
    );
    let bench = Bench::default();
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    let rounds = table.events(EV_ROUND);
    let verdicts: Vec<&str> = rounds
        .iter()
        .map(|r| r["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["land", "conflict", "land"]);
    assert_eq!(rounds[1]["detail"], "src/config.rs");
    // The builder was handed the merge, naming the file, in its own session.
    let asked = agent.agent.asked();
    assert_eq!(asked.len(), 4);
    assert_eq!(
        (asked[2].role.as_str(), asked[2].start.as_str()),
        ("fix", "resume s-1")
    );
    assert!(
        asked[2].prompt.contains("src/config.rs"),
        "{}",
        asked[2].prompt
    );
    // What lands is the builder's merge, checked on main's new tip.
    let checked = table.events(EV_CHECKED);
    let on: Vec<(&str, &str)> = checked
        .iter()
        .map(|c| (c["commit"].as_str().unwrap(), c["base"].as_str().unwrap()))
        .collect();
    assert_eq!(on, [("c1", "b0"), ("c2", "b1")]);
    assert_eq!(*bench.landed.borrow(), ["c2"]);
}

#[test]
fn late_ci_after_a_merge_at_the_turn_to_land_is_waited_for_again_on_that_merge() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Commit(&["src/config.rs"])),
            ),
            // While the review runs, main moves on cleanly: the turn to land merges it in.
            (lands("r-1"), Some(Work::Moves("b1", &[]))),
        ],
    );
    let bench = Bench::default();
    bench.late.set(1);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 1);
    // The second wait lands the merge the checks passed on, not the commit it merged.
    let checked = table.events(EV_CHECKED);
    let merge = checked.last().unwrap()["commit"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(checked.last().unwrap()["base"], "b1");
    assert_ne!(merge, "c1");
    assert_eq!(*bench.landed.borrow(), std::slice::from_ref(&merge));
    let pushed: Vec<String> = vcs.pushed().into_iter().map(|(commit, _)| commit).collect();
    assert_eq!(pushed, [merge.clone(), merge], "{pushed:?}");
}
#[test]
fn a_change_held_past_five_rounds_by_a_conflict_round_lands_once_approved() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    // Round 6, which a conflict round allowed, was held at the boundary, and the person approved.
    let built = vcs.commit(&["src/config.rs"]);
    let (repo, number) = ("acme/app", 9);
    table.append(
        crate::run::EV_ESCALATED,
        json!({
            "repo": repo, "number": number, "rounds": 6,
            "boundary": {
                "paths": ["src/config.rs"], "pr": "u/1", "base": BASE, "merge_rounds": 1,
                "approval": {"reviewed": built, "commit": built, "reviewers": 1, "findings": []},
            },
        }),
    );
    table.append(
        crate::jono::EV_ANSWERED,
        json!({ "repo": repo, "number": number, "answer": "approve" }),
    );
    let agent = Working::new(&vcs, Vec::new());
    let bench = Bench::default();
    let report = table.run(&agent, &vcs, &bench, true).unwrap();
    assert_eq!(landed_in(&report), 6);
    assert!(agent.agent.asked().is_empty());
    assert_eq!(*bench.landed.borrow(), [built]);
}

#[test]
fn the_person_s_approval_of_a_held_change_is_kept_as_the_owner_s() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let built = vcs.commit(&["src/config.rs"]);
    let (repo, number) = ("acme/app", 9);
    let held = |paths: Vec<&str>| {
        json!({
            "repo": repo, "number": number, "rounds": 1,
            "boundary": {
                "paths": paths, "pr": "u/1", "base": BASE,
                "approval": {"reviewed": built, "commit": built, "reviewers": 2, "findings": []},
            },
        })
    };
    table.append(crate::run::EV_ESCALATED, held(vec!["src/config.rs"]));
    table.append(
        crate::jono::EV_ANSWERED,
        json!({ "repo": repo, "number": number, "answer": "approve" }),
    );
    let agent = Working::new(&vcs, Vec::new());
    let bench = Bench::default();
    table.run(&agent, &vcs, &bench, true).unwrap();
    // Of the change and of its boundary change, where `leima land` counts them.
    assert_eq!(vcs.owner_approvals(), [(built.clone(), true)]);
    assert_eq!(*bench.landed.borrow(), [built]);
}
