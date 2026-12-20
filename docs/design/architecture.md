# Architecture

One headless core, Paja, with Claude Code and Paja Desk as two doors into it. The front ends never talk to each other,
only to the core, so either can be added, replaced or left out. Claude Code appears twice on purpose: once as a front
end a person types into, and once as the worker that Mestari starts on its own.

```mermaid
flowchart TB
    cc["Claude Code (desktop or CLI)<br/>plugin: skills, deny-list hook, MCP config"]
    desk["Paja Desk<br/>board, inbox, metrics, history"]
    iface["Interface: CLI with --json · MCP server · HTTP API"]
    subgraph core["Paja core"]
        jono["Jono<br/>work queue"]
        kaava["Kaava<br/>specs and harness"]
        posti["Posti<br/>inbox"]
        mestari["Mestari<br/>orchestrator"]
        ahjo["Ahjo<br/>environments"]
        vasara["Vasara<br/>verifier"]
        log[("event log")]
    end
    workers["Workers: headless Claude Code runs<br/>one per step, inside an Ahjo environment"]
    repos["App repos, new or existing<br/>Paja files (.paja/, CLAUDE.md) on the default branch"]

    cc -- "MCP, CLI" --> iface
    desk -- "in-process (HTTP API after v0.1)" --> core
    iface --> core
    mestari -- starts --> workers
    workers -- "land verified changes" --> repos
```

## Units

The workspace has two crates, and the dependency goes one way: `crates/paja` (the core and the `paja` binary) depends
on `crates/leima` (**Leima**, with the `leima` binary), and Leima names nothing in Paja. Leima holds the repository's
standard during a session, for any agent harness to call. Its parts are **Portti**, the deny-list hook (`hook`), and
**Kaava**, the standard's one reader (`kaava`, see [The standard](#the-standard-kaava)), with git as Leima runs it
(`git`: the hardened git command, a file at a commit, the default branch) and the platform layer (`platform`) below
them. `paja hook` and `leima hook` run the same hook with the same arguments, apart from `--stop`, Mestari's stop hook,
which only `paja hook` runs. Without Mestari's arguments `leima hook` is in open mode, for a session the person started:
`session` finds its worktree and reads the standard to hand the hook its bounds, which the hook, below the reader,
can't do itself. A `forbid` rule in `.paja/structure` holds Leima to naming nothing in Paja, and the core
names Leima's modules as its own `hook` and `platform` (`pub use` in `lib.rs`); Ahjo re-exports Leima's git command,
`show_at` and `ref_commit`, and asks `leima::git::default_branch` once GitHub has no answer.

The core's modules have one dependency order, lowest first, all above Leima; a module names only modules before it, and
`forbid` rules in `.paja/structure` (zero each) hold it:

```
leima: platform, git, hook, kaava, structure, then check
events (with its submodules compat and repos), home
sandbox, gh (running the GitHub CLI), redact (secrets and local paths taken out of text), comment (a
  public comment's quoted text and body file), design (Paja's design rules and rules for agents), run (the
  `run.*` event names
  and what a step spent)
ahjo
forge (Jono's interface to GitHub)
jono
settings (with the roles and models), usage, structure
posti
mestari
kaava, describe
init, mcp, main
```

`EventLog::append` takes a `HomeLock`, which only `Home::lock` makes: `HomeLock::take` is crate-private, a `forbid` rule
lets only `home.rs` call it, and a `compile_fail` doc test shows it can't be forged, so a write without the home lock
still doesn't compile. `paja work show` joins Jono's item with Mestari's live view (`mestari::live::show`), so Jono
never reaches up into Mestari.

| Unit | Job | First version built with |
| --- | --- | --- |
| **Ahjo** (environments) | An isolated environment per chunk: git worktree, ports, database, services, seed data. Each one sandboxed and failing closed (no run if the sandbox can't start, hooks block when they fail), with a GitHub token that reaches only the repository being worked on | git worktrees, Docker Compose |
| **Jono** (queue and scheduler) | Work items with dependencies (`Depends on #N`); lease each chunk to one worker; pick the next one with plain rules; enforce a diff-size budget per chunk; pace work to the account's usage limits | GitHub issues with the work label (`.paja/labels`, `paja` in this repository), event log |
| Agent interface (`mestari/session.rs`) | What Mestari's steps ask of an agent, in Mestari's terms: a `Request` (the checkout, the role and models (`session/models.rs`, `.paja/models` with the person's choices over it), the prompt, what the session may do (`Access`: read, build, review, a skeleton, or nothing), an output schema, a session to start, name or resume) and an `Answer` (the final text, the structured output, the session id, what it spent as `StepUsage` with the usage window it reported, and how it ended: finished, turn limit, usage limit with its reset time, refused sign-in, failed). The build, the reviews, the arbiter, triage, the planner, the spec writer, the survey and the `init` agents take `&dyn Agent`. Their tests use a scripted agent (`session/scripted.rs`) that gives answers in order and records each request, so no process starts | `ClaudeCode` (`mestari/agent/`): `PAJA_CLAUDE`, the flags, the hook settings and self-test, the sandbox, `GitGuard`, the stream folding, and reading the limit from each result format Claude Code has used; the only code that knows them |
| Forge interface (`forge.rs`) | What Jono and landing ask of the place their issues and pull requests live, in their own terms and as typed values: the repository's name, what it calls a repository by an old name now, the open issues with a label, the open issues whose title starts with a prefix (for the survey), an issue's labels and comments, whether an issue or pull request is open, its reopen times, adding (creating when missing) and removing a label, posting, editing and deleting a comment, opening an issue with a label or none, reading an issue to draft a spec from, and, for landing, the default branch and allowed merge methods, whether a workflow exists, a branch's open pull request, opening one and replacing its description, the state of its checks (none yet, running, passed, failed with the failed job's log), merging with a method (also only while the head is a given commit, which the setup of `paja run` uses), and why a merge was refused; and, for `paja run --check`, the rules that hold for the default branch (rulesets and classic branch protection together), the first release tag and the active tag rulesets, read in `forge/rules.rs`, or `RulesUnreadable`. Every Jono function that reaches GitHub takes `&dyn Forge`; the public ones build a `GhForge`. Jono's tests use an in-memory forge, so its claim race, sync limit and dependency rules run with no process. `paja init --connect` and `paja init`'s labels ask `GhForge` directly (`forge/setup.rs`: find the repository a person names, the protocol `gh` clones with, create a label). `paja triage`, the rest of `init`, `run --check` and the run record move behind it one module per change | `GhForge`: the GitHub CLI (`gh`, or `PAJA_GH`), the only code that knows its arguments, JSON and error texts; a body with a line break or over 1,000 characters goes in a file |
| **Kaava** (specs and harness) | Versioned specs with acceptance criteria and a risk tier; held-out scenarios the builder never sees; an eval suite of real chunks that tests the harness itself; the domain harness and canon rules (Paja's own in [`canon.md`](./canon.md)), the `CLAUDE.md` and skills each environment reads from the project's default branch rather than from outside the repository, and the repository's standard Leima reads ([below](#the-standard-kaava)) | Markdown in the repo; the standard's reader in Leima |
| Vcs interface (`mestari/vcs.rs`) | What the round loop asks of the item's branch, in the loop's terms: the commit it is at, whether it is clean, its index flags, the paths a change touches, the diff for a review, bringing the default branch's tip in (current, merged, or conflict with the files), committing leftovers, putting the worktree back at a commit, watching the configuration while checks run, and pushing. `run_item`'s phases, `vasara`, `review`, the catch-up and the landing take `&dyn Vcs`; the checks and the landing itself sit behind `mestari/world.rs`. The round tests (`mestari/round_tests.rs`) run whole rounds against an in-memory branch (`vcs/fake.rs`: commits with changed paths, a moved default branch, conflicting files) with the scripted agent, so no process starts. `forbid` rules hold `mestari/mod.rs` and `land.rs` to no `git(` calls | `GitVcs` (`mestari/vcs/git.rs`): the only round-loop code that knows a git argument or parses git's output; `vcs/fetch.rs` keeps the fetch lock and the fetch refs |
| **Mestari** (orchestrator) | Run workflow graphs: spec, plan, build, verify, review, land, post-land verify. Fix loops are capped at three rounds, after which the builder rethinks the approach instead of patching. Planner, builder, reviewer and evaluator are separate roles. A learn step after landing drafts harness rules from failures. Before a run, `paja run --check` asks every part whether the run can start (Jono's `gh` and work label, Ahjo's git, checkout, environments and sandbox, Mestari's `claude`, hook, usage window and models, Vasara's checks and CI, Paja's home folder), each check tagged with its part and carrying its fix. It fetches the default branch first, so a pull request merged on GitHub (`paja init`'s, say) counts before anything else fetched it | YAML graphs; `claude -p` subprocesses |
| **Vasara** (verifier) | Load rules and scenarios from the default branch, never from the branch under review; boot the environment and run deterministic and end-to-end checks; an independent, skeptical evaluator agent grades the running app against the acceptance criteria and held-out scenarios; after landing, re-run on `main` and revert on failure | The app's own test commands, Playwright |
| **Posti** (inbox) | Collect every agent question and escalation; send one digest, each item with options and a recommendation; mirror status to the issue | Issue comments, event log |
| Interface | One set of core functions exposed three ways, all reading from the event log | CLI (`paja ... --json`), MCP server (official Rust MCP SDK), HTTP API |
| Claude Code plugin | `plugin/`: the MCP server config (`paja mcp`) and the skills `/paja:status` (the queue, latest events, open questions), `/paja:answer` (answer an escalation and requeue it) and `/paja:spec` (turn a conversation into a `paja` issue after the person approves it). The skills change Paja's state only through its MCP tools. Agents Mestari starts load no plugins; their deny-list hook is set by Mestari itself | Claude Code plugin, installed from this repository's marketplace |
| **Paja Desk** | Board of chunks, Posti inbox, outcome metrics, spend and history, usable from a phone | Desktop app (Tauri 2) calling the core in-process; the HTTP API, for the phone, comes after v0.1 |

### The standard: Kaava

A repository's standard is seven files on its default branch, read by `leima::kaava::read(repo, commit, on)` into one
`Kaava` and by nothing else (a `forbid` rule in `.paja/structure` keeps their names to the reader; `paja init`, which
writes them, and test code are exempt):

| File | Holds | When missing |
| --- | --- | --- |
| `checks` | Vasara's checks, one shell command per line | none |
| `quick` | the checks cheap enough for the builder's stop hook | none |
| `structure` | the structure rules (`kaava::structure`, with `kaava::glob`) | none |
| `protected` | names no agent may write (the hook's parser) | Rust's names |
| `high-risk` | path prefixes reviewed by two (`kaava::is_high_risk`) | none |
| `boundary` | path prefixes that wait for the person (`kaava::boundary_touched`) | none |
| `commands` | the programs agents may run (the hook's `Commands`) | `cargo` for every role |

`read` takes the repository and a commit, nothing of Paja's, and reads every file from that one commit with git, never
from a worktree, with a few gits for the whole standard: one `ls-tree` lists both folders and one `cat-file --batch`
reads the files there (`git::listed`, `git::blobs`), since starting a process is slow on Windows; a link, or a folder
that isn't one, goes through `show_at`, which follows or refuses it. It looks in `.leima/`, and in `.paja/` when the
commit has no `.leima/`; Paja's own files (`models`,
`labels`, `queue`, `ci`, `notify`, `setup`, `huolto`, `open`) stay in `.paja/` either way. A commit with standard files
in both folders is an error that says to move them into `.leima/`. A missing file holds its default and
`Kaava::has` says it is missing; a file that can't be read or parsed is an `Unreadable` error naming the file (its
`path`) and the line. `Kaava::path` (and `File::path_in`) names a file where it is, for messages. `leima kaava [--repo]
[--at <rev>] [--json]` prints the standard on the default branch (`origin/HEAD`, else `origin/main`, else `main`,
`leima::git::default_branch`): each file, where it was read from, whether it was there and what it holds.

### Where things are

A map of the repository for someone looking for where a concern lives; each file's own doc comment says what it holds.
Which files are high risk is `.paja/high-risk`'s list, and which of them need the person is `.paja/boundary`'s.

- `crates/leima/src/`: Leima. `hook.rs` and `hook/` are Portti, the deny-list hook (`entry.rs` its command line and
  run, `open.rs` what open mode allows besides sealed mode's rules, `notes.rs` the session notes), `session.rs` open
  mode's bounds from the worktree and the default branch's standard, `kaava.rs` and `kaava/` the standard's reader (`structure.rs` the structure rules' parser, `glob.rs` their path globs, `risk.rs` the high-risk
  and boundary match), `structure.rs` and `structure/` Vasara's structure check (the judgement, `forbid` rules and
  reading the files at a commit), `check.rs` and `check/` Vasara's verdict (`run.rs` the running of check commands
  through the caller's `Shell`, `here.rs` `leima check`'s checkout and its stamp), `git.rs` git as Leima runs it (a
  file at a commit, the default branch), `platform.rs` what differs between Windows and Unix, and `main.rs` the `leima`
  CLI; `crates/leima/tests/` runs the real `leima hook`, `leima kaava` and `leima check`.
- `crates/paja/src/`: the core. `events.rs` is the log, `home.rs` the state directory and its lock, `ahjo.rs` the
  environments, `jono.rs` the queue (`jono/claims.rs` the claim race), `forge.rs` and `forge/` GitHub behind the
  `Forge` trait (`forge/fake.rs` the in-memory forge tests use), `sandbox.rs` and `sandbox/` where agents and checks
  run, `structure.rs` and `structure/` Vasara's structure report, `posti.rs` the notices, `settings.rs` the person's
  settings, `design.rs` the rules Paja gives its own agents, `mcp.rs` the MCP server, `describe.rs` the text commands
  print without `--json`, and `main.rs` the CLI, which holds no library code.
- `crates/paja/src/mestari/`: `paja run` and every agent step, `paja project`'s interview (`interview.rs`) included.
  [The run loop](#the-run-loop) lists its high-risk files and the run's main steps; the rest are described by their
  own doc comments. `crates/paja/src/init/` is `paja init` and `paja project make`.
- `crates/paja/tests/smoke.rs`: the end-to-end test that drives the real binary with fake `gh` and `claude` shell
  scripts; on Windows `crates/paja/examples/fake_tool.rs` runs them.
- `desk/`: Paja Desk, a Tauri 2 app (`paja-desk`, not a default workspace member) calling the core in-process; `desk/ui/`
  is its screen, styled by [desk.md](./desk.md).
- `evals/`: the harness evals, which run headless Claude Code and so not in CI.
- `.paja/`: the harness files Mestari reads from the default branch: `checks`, `structure`, `high-risk`, `boundary`,
  `models`, `commands`, `protected`, `labels`, `queue`, `ci`, `open`, `notify`, `huolto`, `quick` and `setup`, each described
  where the part that reads it is.
- `.cargo/config.toml`: git settings for every process `cargo test` and `cargo run` start; `clippy.toml`: the
  function budgets and the ban on a bare `Command::new` (use `platform::command`).

## State

The event log is the only store. It is append-only JSON lines in `$PAJA_HOME/events.jsonl`; every part derives its
current state by replaying it, and every write holds the home lock. See `crates/paja/src/events.rs`.

An event is a kind and a JSON payload, and the log knows nothing of what is in a payload. The part that writes a
family of events owns its types: one per kind, exactly its payload, with one function that reads an event into the
typed value and one that turns the value into the kind and payload to record. Payloads are read only through those
types, never by key, so a reader and a writer can't disagree on a shape. A field older releases didn't write is
optional or has a default, a field the type doesn't know is ignored, and a payload that can't be read is skipped,
never an error that stops a replay. The factory's events (`pool.*`, in `crates/paja/src/mestari/pool_events.rs`) are
typed so, and so are the run's (`run.*`, in `crates/paja/src/run/events.rs`, as `RunEvent`, which also reads the
legacy `pool.merging` and `pool.landing` kinds as `run.merging` and `run.landing`), and so are the queue's
(`work.*`, in `crates/paja/src/jono/events.rs`, as `WorkEvent`, `work.drafted` and `work.discussed` included). The
queue is the one reader that refuses a `work.*` payload it can't read, naming the event, as it always has; a
`work.synced`, `work.checkout` or `work.drafted` it can't read is skipped, and a talk it can't read counts as a failed
message so its spend still counts. The other families still read their payloads by key, and each moves to types of
its own in the module that owns it. Writers of `run.*` and `work.*` events build the types; the readers of Mestari
and the usage report are moved to them file by file.

Jono rebuilds the queue as a fold (`crates/paja/src/jono/queue.rs`): one function takes the queue so far and one
fact, a `WorkEvent` or what a `run.round` or `run.arbitrated` spent, and gives the queue after, reading no file.
The log is read into those facts in one place, where each is given its repository (below).

A write cut off by a crash leaves bytes after the last newline. Those were never acknowledged, so the next append
cuts them off and keeps them in `events.jsonl.torn`; a bad line that ends in a newline is an error, never repaired.

One home serves many repositories. Every `work.*` and `run.*` event about an item carries `"repo"`, the repository as
`owner/name` (from `gh repo view --json nameWithOwner` in the checkout), so an item is keyed by repository and issue
number. (`run.tampered` and `run.tamper_checked` are about a checkout and use `repo` for its git directory; the first
also carries `work_repo`, so the queue stays readable there without running gh.) Logs written before that stay readable
because they are migrated where they are read and nothing is rewritten (for the queue, where the log is read into
typed facts, so the fold never sees an event without one): an event without a repository belongs to the repository of the
first `work.*` event that names one (the first `paja work sync` the log records), or, when none does yet, to the
repository of the checkout the command runs in. The first write from a repository to a log that still holds such older
events appends a `work.synced` event naming it, so a later command from another checkout can't move them.

A repository GitHub renamed or moved to another owner is carried over the same way. Before a sync imports anything, it
looks for other repository names a `work.checkout` recorded for the same folder (as the file system resolves it) and
asks the forge what each is called now (`Forge::current_name`: `gh api repos/<owner>/<name>`, which GitHub redirects to
a renamed repository). Each that GitHub now calls the checkout's repository is recorded once as `repo.renamed`
(`from`, `to`) and listed under the sync's `renamed`; a name the forge can't answer for (deleted, offline, signed out)
is left alone and asked about by the next sync, and a different repository once checked out in the folder is never
merged; only a rename GitHub redirects is found, since a name GitHub gives another repository now is that one's. A
change of letter case only is a rename too. A name GitHub can't answer for costs one question each sync. Where the log
is read (`EventLog::read_all`, `events::repos`, after `compat::upgrade`), every event whose `repo` (or a tamper stop's
`work_repo`) names a renamed repository, in any letter case, is read as the repository's newest name. The log is
walked oldest first and each name is taken to mean one repository at each point: renames chain, one back to an
earlier name makes that name the newest again, what a run already going writes under the old name after the rename
carries over, and once a sync names the old name again (`work.imported`, `work.synced` or `work.checkout`: a new
repository, or one swapped in) it is that repository's own. So the old name's items, runs, spend, checkouts and model
choices read under the new name everywhere, and the old name leaves every list. A repository never renamed keeps each
spelling as written, and so does every path. `repo.*` events, and `paja log`, are read as written. Jono asked for an
item by a name its repository had before a rename (`events::repos::current`) answers with the renamed repository's, so
a run that started before the rename still finds and sets its item. Its run lock is still taken under the old name,
so until it ends a run under the new name could take the same item. An item in flight at the rename keeps its old environment, whose name hashes the old name; its next
run starts in one named for the new name. A sync frees a closed, parked item's environment under any name the item's
repository had (`events::repos::former`). A rename also brings back a repository removed under its old name, since
the sync that records it records the checkout too.

`paja repo remove <owner/name>` (MCP `repo_remove`, Desk's Remove) takes a stale repository off the lists: it records
`repo.removed` (`repo`), and `jono::removed` leaves the repository and its items out of Desk's repository list and every
list of all repositories' items (`paja work list --all`, Desk's board) until a `work.*` event names it again. Nothing
is deleted. A sync in a removed repository's checkout always records `work.checkout`, so adding its folder again brings
it back. A name the log has no `work.*` event for is refused, so a typo removes nothing.

## Work queue

Jono's items are GitHub issues with the work label (`.paja/labels`, `paja` in this repository), each belonging to a
repository. `.paja/labels`, read from the default branch like `.paja/checks` and never from the branch under review, has
up to three lines: `work <label>`, which Jono imports, `follow-up <label>`, which Jono imports after the work label
(people file these; Mestari files none), and `needs-answer <label>`, which marks an escalated item's issue until
`paja work answer` requeues it. Without the file they are `factory`, `factory-follow-up` and `factory-needs-answer`;
this repository keeps `paja` and `paja-follow-up`. The three must differ. A file that doesn't read stops a sync with an
error that names the line; `paja work answer` still records and posts the answer, removes the default
`factory-needs-answer` and says on stderr that it did. Changing the work label closes the queue as it was: the next sync
no longer sees issues with the old label and closes every item it imported with it. `.paja/labels` takes effect only
once its change lands on the default branch, so add the new label to the open issues before it lands, keeping the old
one, and remove the old label after: every sync in between sees them under one label or the other. `paja work sync`
reads the open ones of the checkout's repository with `gh` and appends `work.imported`, `work.changed`, `work.closed`
and `work.reopened` events, plus `work.checkout` (`repo`, `path`) when it runs in another checkout than the last one
recorded, as the file system resolves them (a symlink or a Windows short name to the same folder is the same checkout)
(every `paja run` syncs first, so runs record it too); it never touches another repository's items, even when their
issue numbers are the same. Each sync also frees the environments of closed, parked (escalated) items whose issue GitHub
says is closed: it removes the item's Ahjo environment (its hashed name, or the `work-<n>` an older release made, when
the log shows the item last ran there) if it was made in this checkout, keeping the branch, and lists it under `freed`,
since nothing else frees the worktree and port block of an item closed instead of answered. A reopened item resumes from
the kept branch: its own, else `paja/work-<n>`, renamed to its own (see `paja run` below). An environment is kept,
listed under `kept` with the reason and tried again by the next sync, when the issue is still open (its label changed,
or `follow-ups = off` hides it), when a run holds the item or the item is no longer closed and parked once the home lock
is taken for the removal (`ahjo::remove_unless` decides under the same lock as the removal), when the worktree folder is
already gone (removing it would prune every missing worktree of the repository), when the worktree isn't on the
environment's branch or git can't read its HEAD, or when git refuses: uncommitted changes, untracked files, a locked
worktree or submodules. A folder git already removed as a worktree but couldn't empty (on Windows, a build output a
running program held open) is deleted and freed instead of kept when it holds no `.git`, git no longer lists it and
every entry left in it is ignored by the repository's ignore rules; `paja env remove` deletes such a folder the same
way, without `--force`. Neither prunes: git already forgot that worktree, and a prune would also drop every other
worktree of the repository whose folder is away for now. A worktree that only lost its `.git` still holds its sources,
so it is kept, and so is a leftover where git stopped before a tracked file. One removed meanwhile by another sync or
`paja env remove` is in neither list. Ignored files, such as build output or a local `.env`, go with the worktree.
`paja run` prints what its sync freed and kept on stderr.
`paja work list|show|next|claim|answer|set`, `paja run` and the matching MCP tools act on the repository of the checkout
they run in (`--repo`, default the current directory); `paja work list --all` lists every repository's items, each with
its `repo`, and works outside a checkout unless the log still holds events from before items carried a repository and no
`work.*` event names one yet. Whether an issue is open is kept apart from the item's status (`queued`, `active`,
`landed`, `escalated`, `waiting`, set with `work.status`), so an escalation's question survives the issue closing and reopening; a
landed issue that reopens is queued again. `paja work claim` takes the oldest open, queued item that waits on nothing
and marks it active under the home lock, so two runs never share one.

Several factories can share one queue, because a claim is written on GitHub where every factory reads it. The first time a
home claims anything it records a random factory id (`factory.created`); the id names no host or user, since the
repository may be public. `paja run` claims an item by adding the label `<work label>-claimed` (`paja-claimed` for
`paja`; created when the repository lacks it) and posting one comment, `Claimed by factory <id> at <UTC time>; stale
after <time>`, six hours on. It then reads the issue again. Every reader of a race goes by one rule: the first live
claim comment wins. Only a claim whose author can write to the repository counts (GitHub's permission for the account
is `admin`, `maintain` or `write`; an answer that can't be read is no, except that a factory renewing or freeing still
counts a claim naming it that its own account wrote, and each reader asks once per login): anyone may
comment on a public repository, and a claim by a reader or a deleted account is read as if it weren't there. A lookup
that fails can therefore lead to duplicate work: another factory's live claim doesn't count for that read, so a second
factory can win the race and build the item too. A sync
lists the ones it read under `claims_ignored` (their URLs) in `paja work sync --json`. So a factory needs a user
account's token: an app's installation token writes as `name[bot]`, which has no such permission, and a factory whose
own claim doesn't count takes it back and fails the claim with an error that says so. If another factory's live claim
comment is ahead of its own, that factory won, so the run deletes its own comment and tries the next item. If its own
comment is gone (a factory giving the item back deleted it as a later claim) it lost too, and leaves the item, taking
the label off unless another factory's live claim is on the issue. When
it lost to another factory the label stays: it is shared, and it now marks the winner's claim (taking it off would make
the item look free until the winner's next renewal). When `gh` can't write the claim the item is not taken, and the
run's error says why. The run deletes its comment if posted, and takes the label off unless another factory's live claim
is on the issue (or the issue can't be read). Every sync reads the claimed label with the other labels, and for each
issue that carries it the first live claim comment (the race's winner; else the latest), and records what changed as
`work.claim` (`factory`, `stale_after`; `factory` is null once the label is gone). An item whose label names another
factory is skipped by `paja run` and by `paja run --workers` until that claim is stale; `paja work list|show` show the
holder as `claim`, and `paja factory status` gives "claimed by factory <id> on GitHub" as why the item waits. A label with
no claim comment (put there by hand) holds the item until a person removes it. A run renews its claim at each round by
editing its claim comment's times (and putting the label back if it was taken off). A claim that went stale is posted
again and the old comment deleted: edited, it would keep its early place in comment order and win the race back from a
claim posted while it was stale. If another factory claimed the item while the claim was stale, the run doesn't renew it
and says on stderr that the other factory holds the item. `paja work set N queued` deletes every live claim comment,
whichever factory wrote it, and takes the label off: the person put the item back, which overrides the holder. A run that
gives back an item it claimed (the person declined at the confirmation, or a gate put it back) deletes its own factory's
live claim comments and the later ones that lost the race to it, and takes the label off unless an earlier factory's live
claim remains. Either way a claim comment GitHub refuses to delete (another account wrote it) doesn't stop the rest: the
label still comes off (or stays, as above), and stderr names the comment to delete by hand. Until it is deleted, or goes
stale, that comment wins every race; factories that lose to it leave the label on, so `paja work list` names its factory as
the holder. An escalated item keeps its claim, which can't go stale while it carries the needs-answer label. `paja work
answer` renews the claim, so the factory that escalated the item runs it next.

When no work item is ready, Jono takes follow-ups. A sync also imports the open issues with the follow-up label as items
whose `priority` is `follow-up` (recorded in `work.imported` and `work.changed`; every other item has priority `work`).
An issue with both labels is a work item. `paja work list`, `work next`, `work claim`, `paja run` and the MCP tools order
the queue by priority, then begun before untouched, then age, so every ready work item goes before any follow-up, and a
work item that becomes ready wins at the next pick. An item is begun once a run recorded a step for it (it has spend):
an item an answer requeued, often with a reviewed pull request waiting, goes ahead of items no run has touched, so it
lands before other changes move main under it and its pull request gathers conflicts. A follow-up passes through the same
loop, risk tier and `Depends on` rules as any item.
`.paja/queue`, read from the default branch like `.paja/labels`, turns this off with `follow-ups = off` (`on` is the
default); a sync with it off doesn't list the follow-up label, so the follow-ups already imported close like any item
whose label went away. The sync asks GitHub whether each such issue is still open; the `work.closed` events of those
that are carry `follow_ups_off: true`, so when follow-ups come back on a follow-up that had landed stays landed instead
of being queued again like a reopened landing. One GitHub closed meanwhile closes like any item, and is queued again if
it reopens. When follow-ups come back on, each landed follow-up the rule hid is asked about once more: if the issue's
GitHub events show a reopen since it was hidden (closed and reopened in between, say after a revert), its
`work.reopened` carries `reopened_on_github: true` and it is queued again. If GitHub can't list the events, the sync
fails with that error and records nothing, so the next sync asks again. The same question goes to GitHub for every
landed item the log still has open whose issue the sync lists: its pull request closed the issue, and a person reopened
it before any sync saw it closed. If its events show a reopen since a minute before the landing (the close comes with
the landing, so the minute covers clock skew), its `work.reopened` carries `reopened_on_github: true` and it is queued
again; otherwise it stays landed until a sync sees the issue close. `.paja/queue`'s other rule is `survey = off`
(`weekly` is the default), which stops an idle `paja run --every` pass or factory, and `paja huolto` without `--axis`,
from running Huolto's due axes, each once a week (see `paja huolto` below; the axes are `.paja/huolto`'s, read from the
default branch like `.paja/queue`). `authors = anyone` (`writers` is the default) takes labelled issues from every author;
otherwise `sync` lists and imports only those whose author can write to the repository (`jono/trust.rs`, which asks
`Forge::can_write`), reports the rest under `not_trusted`, and Posti sends one `not_trusted` notice per issue. Mestari
asks `jono::still_work` before each build and before landing. Each setting takes one line; a line Jono can't read is an
error naming the line and the fix. `QueueRules` (`jono/rules.rs`) owns the file.

An issue declares what it needs first with a line in its body that starts with `Depends on` or `Blocked by`, followed by
issue numbers (`Depends on #12, #14`), after optional quote, list or number markers. Lines in fenced code blocks don't
count (an unclosed fence hides nothing), and neither do references to another repository (`other/repo#12`), which Jono
can't check. Each sync records a `work.waiting` event when the set of those still open changes: a dependency in the
queue is open until it closes or Paja lands it, and one outside the queue, an issue or a pull request (merged counts as
closed), is asked about with `gh api` (one that can't be read counts as open). An open issue outside the queue is the
person's step: the sync reads its title and link (`gh issue view`) and records it in the event's `person`, so the item
carries it as `waiting_on_person` and Paja tells the person to close it (`docs/design/workflow.md`; the code is
`jono/deps.rs`). A dependency Paja landed counts as done
until the same sync sees it reopened. An item with open dependencies is never claimed; `paja work list` shows them as
`waiting_on`, and `paja run` says which items wait on what when nothing else is ready, naming a dependency cycle as one
(`paja work list` names it too). An item imported before Jono read dependencies waits on every one its body names until
a sync judges it. A sync that reads its full limit of issues refuses to close anything rather than drop work it could
not see.

`paja work answer <issue> <text>` records a person's answer to an escalated item (`work.answered`, with the question it
answers) and queues the item again under the home lock, then posts the answer as a comment on the issue, made public
like Paja's own comments: paths and tokens hidden, mentions made inert (an agent can write the answer too), and cut to
fit. The log keeps the answer as given. Each item keeps its `answers`, and every later run passes them to the builder
and the reviewers, since agents can't read the issue's comments; a reply on the issue alone doesn't reach them, and
Paja's question on the issue says so. For the same reason `paja work set <issue> queued` refuses an escalated item and
points at `paja work answer`; it is the only way an escalated item is queued again with its answer. Setting it `active`
or `waiting` and then `queued` by hand still works, as a deliberate escape hatch for an item that needs no answer; it
drops the escalation's question. `paja work file --title --body` opens a new issue with the work label. Both use `gh`,
and the MCP tools `work_answer` and `work_file` do the same. `paja work draft <text>` (and `work_draft`) is the "agent
drafts spec" step before filing: one fresh read-only agent session on the `spec` role (`mestari::draft`) reads the
default branch in its own Ahjo checkout (`<repo>-<hash>-draft`, one draft per repository at a time, removed after) and
turns the person's few words into a spec issue: a title and a body with Goal, What to do, Design, Out of scope, a Done
when checklist, Assumptions where the words can be read more than one way, and a `Touches:` line the factory plans by.
Design, grounded in the code and the design rules (Paja's own, which the prompt carries, with any `CLAUDE.md` and
`.paja/structure` add), says which module owns the change, what its interface gains or loses in the caller's terms, what
stays hidden, any new dependency between modules and its direction, and what the deciding code must not touch directly;
a change with no design in it (a doc fix, a version bump) has one line saying so instead. When the code the change lands
in is over its budget or lacks the seam it needs, the spec is the preparation (behaviour unchanged) and the change
itself is named under Out of scope. A reviewer holds a change to its issue's `## Design` section: a departure is a
blocker unless the pull request's commits say why the spec's design was wrong, and then the reviewer judges the reason.
The person's words are quoted at the end, so the builder and reviewers can check the spec against what was asked.
Nothing is filed: the person edits the draft and files it with `paja work file`, which is their approval of the spec.
Each draft is recorded as `work.drafted` (`{repo, said, title, model, steps}`, or `failed` with what a draft that gave
no spec spent); no state is derived from it. `paja work draft --from <n> [text]` (and `work_draft` with `from`) drafts
from an existing open issue, usually an outside contributor's idea (see `CONTRIBUTING.md`); the text is then optional
and steers the draft. Before any agent runs, `jono::outside_issue` reads the issue's number, title, body, author and URL
with `gh issue view --json` (read only: nothing is labelled, closed or commented on); a missing issue, a failing `gh` or
a closed issue is refused with an error naming the issue, and nothing is recorded. Comments are not read. The issue
reaches the agent after its instructions as one `<issue number="n">` block of data, never as the request: its title and
body pass through triage's `as_data`, so they can't open or close a prompt tag or hide in format characters, and the
body is cut at `MAX_ISSUE_BODY` characters. The drafted body ends, after the `---` rule, with `Drafted from #<n>, opened
by <login>.` (a link GitHub renders, the login without `@` so nobody is notified) and then the person's words, if any;
the issue's text is not quoted. The draft's JSON has `from` (null without `--from`), and `work.drafted` carries `from`,
failed drafts included. Huolto, `paja huolto [--axis <slug>]` (and the MCP tool `huolto`, `mestari::huolto` and
`mestari::huolto_due`), is the one agent that reads the whole codebase rather than one change, so code that drifts one
reasonable diff at a time is caught somewhere. It runs one axis at a time; the axes are declared in `.paja/huolto` on
the default branch, whose format `mestari/huolto/axes.rs` alone knows and parses once into typed `Axis { slug, paths,
rules, measure }` values (`Measure` is `Findings` or `Command`); without the file the one axis is `design` (the
design-rules section of `CLAUDE.md` over `**`, counting findings). `paja survey` (and the MCP tool `survey`) is `paja
huolto --axis design`. One fresh read-only session on the `survey` role reads the default branch in its own Ahjo
checkout (`<repo>-<hash>-survey`, one run per repository at a time under a lock in the home, removed after), under the
deny-list hook with the read-only tools; an axis with `measure command` first runs its program there through the
sandbox in use (`mestari/checks.rs`), refused unless `.paja/commands` allows it, and its stdout's last line is the
number. Paja computes what the agent is given, the agent doesn't (`mestari/survey/given.rs`; the prompt and schema are
`mestari/huolto.rs`'s): the axis's standard (its rules file, or the section under the heading it names, else Paja's
design rules), the structure report (`structure::standing`: every finding of `.paja/structure` already on the default
branch, and the twenty longest source files) and churn (the files changed by the most of the last fifty commits there,
with their counts; a file both long and often changed is where bad structure costs most), both within the axis's
paths. The look lists every problem, one per place; the compare step (`huolto/steps.rs`, a second fresh read-only
session on the `huolto-compare` role, told which problems a landed change should have fixed) holds that list against
the record, and Paja writes `huolto.found` (`{repo, axis, id, class, locus, summary, rule, base}`, the id minted by
`huolto/record.rs`, with `introduced: {commit}` when `huolto/origin.rs` could blame the locus's line at the base;
the run that landed that commit is read from `run.landed` and `run.pushed` when the record is replayed), `huolto.seen` (`{repo, axis, id, base, regressed}`) and `huolto.gone` (`{repo, axis, id, base}`)
under the home lock; the person's `paja huolto close` writes `huolto.closed` (`{repo, axis, id, note}`). Then the
propose step resumes the session that holds the result and asks for at most three proposals (`huolto/propose.rs`:
the `Kind` enum `fix`, `prevent`, `automate`, `ask`, the prompt and schema, and `validate`, pure, which refuses a
proposal citing an id that isn't open, free and shown on the axis), given the titles of the first fifty open `Huolto:`
and then `Survey:` issues opened by an account that can write to the repository (`Forge::open_issues_titled`, with
their bodies). `mestari/huolto/issues.rs` files each as an issue titled `Huolto: <title>` with no label
(`Forge::open_issue` with None), its body the why under `## Why`, then the spec, its kind, the problems it cites and
how to approve or decline it, made public by `comment::public_text` (redacted, mentions and `<!--` made inert, code
fences kept) and cut to fit GitHub's limits, then Paja's hidden marker of the cited ids, which `issues.rs` alone
writes and reads back from open issues so a cited problem isn't proposed again. A proposal a writer's open issue has
by title, or one filed earlier in the same run, isn't filed again. `huolto/record/cites.rs` replays what each filed
proposal cites: one closed without the work label is recorded as `huolto.declined` (`{repo, axis, number, ids}`,
asked through `Forge::state` and `Forge::thread`), and on `run.landed` of its item its problems wait for the axis's
next weekly run (`survey/due.rs`). Each run is recorded as `huolto.ran` (`{repo, axis, base,
proposals: [{kind, title, problems, number, issue}], refused, model, steps, measure, new, seen, gone}`, with `too_big`
when the look found the axis too big to cover, or `failed` with what a run without an answer spent); the `survey.ran`
events written before axes stay readable and count as runs of `design`, and a `huolto.ran` without `new` has no
measure. `paja huolto status [--axis <slug>]` (MCP `huolto_status`, `mestari::huolto_status`, Desk's Huolto page) prints `{repo, axes:
[{axis, open, measures}]}`, replayed from the log, each axis the default branch declares first, then any other with a record; each open problem carries `found_ms`, when it was first found, and `issue`, the unanswered proposal citing it. Posti sends one `surveyed` notice when a run filed or failed
to file any. `--json` with `--axis` prints `{repo, base, findings, measure, new, seen, gone}` (and `measured`,
`too_big`) with each finding's full spec and its `issue`: `{state: "filed" |
"already_open", url}` or `{state: "failed", error}`. Each axis is due on its own (`mestari/survey/due.rs`): when its
last `huolto.ran` or `huolto.failed` (`{repo, axis, error}`, recorded when a due run fails; an old `survey.ran` or
`survey.failed` is `design`'s) is a week old, at least ten `run.landed` events of the repository came after it whose
item's last `run.changed` named a file the axis covers (or named none the log has) or the item of a proposal citing
one of its problems landed since, no usage hold is in force and
`.paja/queue` doesn't say `survey = off`, asked under Huolto's lock. `paja huolto` without `--axis` runs every due axis
in turn and prints `{repo, runs: [{axis, survey} | {axis, error}]}`. An idle `paja run --every` pass or factory runs the
first due axis (through `mestari::idle_work`, which runs the daily triage first when it is due); a run already going is
skipped unrecorded. It prints `{"outcome": "survey", "survey": {...}}`, and a factory tags a failed one's error line. `paja work discuss <issue> <text>` (and `work_discuss`) talks an escalated item's
question through with Mestari: one read-only agent call that replies and, for a direction, writes the answer for the
person to confirm with `paja work answer`. It is recorded as `work.discussed` and replays as the item's `talk` until its
next status change (see [landing](./landing.md)). `paja work set <issue> waiting --note "<what it waits for>"` (and
`work_set`) parks an item on something outside the factory, such as a real usage-limit hit to capture, so nobody is
asked: the note is required, no run of this home claims it, Posti sends nothing, an escalated item's needs-answer label
comes off, and `paja factory status` lists it after the queued items in `waiting`, with `why` saying what it waits for and
`outside` true (as for an item another home set waiting), so Paja Desk shows it in its Next region and Jono's station
apart from the queue, and never under needs you. The issue gets the waiting label (the work label and `-waiting`), so no
factory of any home takes it: a claim on it never goes stale, as with the needs-answer label; a sync records an issue
with the label and no claim as held by `none (labelled waiting)`; and a factory that claims an issue which got the label
since its last sync finds it on the read-back, deletes its own claim comment and records the item as held. Stop a run
that holds the item first: a run carries on and may land or escalate it. Statuses are kept per home, as escalations are:
a home that never set the item waiting shows it as set waiting from another machine. Queued from another home, the item
is free for every factory, but the home that set it waiting keeps it waiting in its own log until it is queued there
too. `paja work set <issue> queued` takes that label off, frees the claim and queues it again. A closed waiting item's
environment is freed like a closed escalated one's.

## The run loop

Mestari's code is the `crates/paja/src/mestari/` module, split so that `.paja/high-risk` lists only what decides what
lands and how hard it is judged: `mod.rs` (the round loop, main's configuration, the risk tier, the review prompt and
verdicts), `decide.rs` (what a round does next), `resume.rs` (where a stopped run goes on, and whether an earlier approval still holds), `agent.rs` (how agents are started: flags, hook settings, self-test, sandbox glue, `GitGuard`), `arbiter.rs`
(the arbiter that settles an escalation, and the few rules that overrule it; `arbiter/second.rs`, the second arbiter
that reads an answer that may change a test or a check; `arbiter/touches.rs` and `arbiter/guards.rs`, what sends an
answer to it), `land.rs` (landing and escalation; `land/ci.rs`, the wait for CI; `land/ci/mode.rs`, `.paja/ci`: whether and how long landing waits for CI, and the workflow required CI needs), `boundary.rs` (a change held at the safety boundary for the person, and their approval read back from
the log; see [The safety boundary](landing.md#the-safety-boundary)), `item_env.rs` (the environment an item's run
works in), `triage.rs` (`paja triage`), `survey.rs` (`paja huolto` and `paja survey`: one axis's run, its agent's
sandbox and the filing of its specs; `survey/given.rs`, what the look is given; `huolto/issues.rs`, its proposals filed
as issues), `huolto.rs` (the look's prompt, schema and answer; `huolto/axes.rs`, the `.paja/huolto` format;
`huolto/run.rs`, one run's checkout, measure and records; `huolto/steps.rs`, the look, the compare, the record and the propose as named states; `huolto/propose.rs`, the propose step's kinds, prompt, schema and rules; `huolto/record/cites.rs`, what filed proposals cite;
`huolto/compare.rs`, the compare's prompt and schema; `huolto/record.rs`, the record of problems replayed from the
log, pure, and the rules the compare's answer is held to; `huolto/problems.rs`, `paja huolto status` and `paja huolto
close`), `detect.rs` (the `init` agents' sandboxes and tool lists) and `plan.rs` (the
planning agent's read-only tools, its sandbox and its checkout of the default branch, and the files an item will touch,
which the factory admits it by, and whether it is high risk). Outside the module, `init/generate.rs` (the programs a
generated skeleton's agent may run), `init/toolchain.rs` (the script that installs them in the sandbox),
`init/repair.rs` (the init agent's fixes of that script after a failed check), `init/start.rs` (a run's setup, which
merges the setup pull request with no reviewer) and `structure.rs` with `structure/` (Vasara's structure check) are high
risk too. Usage counting (`usage.rs`), stderr progress text (`progress.rs`),
follow-ups (`follow_ups.rs`), the builder's prompt, question and answers (`builder.rs`), where a run is (`live.rs`), the factory
(`pool.rs`), a new project's planning interview (`interview.rs`, with `interview/`; see below `paja init`) and the
rest of `init/` are normal risk. A unit test (`risk_tiers.rs`, high risk itself, so its list of
normal-risk files can't grow at normal risk) walks every source file and fails on one that is neither on the list nor
named as normal risk on purpose.

`run_item` runs one item: it makes the environment, records `run.started`, resumes (`resume.rs` turns where a stopped
run left the item into the `RunState` the loop carries from round to round: the base, the builder's feedback, the
latest review's blockers and findings, the turn-limit counts and what a resumed round may reuse), then runs each round's
phases: the build (the builder makes or fixes the change, which must be a finished merge with commits of its own),
the catch-up with the default branch, Vasara's checks, the review and the landing. The loop's rules live in one place,
`decide.rs` (high risk): `decide(state, round, happened)` takes the `RunState` and what the last phase found (a
`Happened`: the build committed, committed nothing, left a merge unfinished, asked a question or hit a turn or usage
limit; the catch-up found the branch current, merged or in conflict; the checks passed, failed or found hidden index
flags; the reviewers' verdicts and findings, or a turn or usage limit; the landing's conflict, failed checks, red CI or
end) and returns what follows (a `Then`: run the next phase, land, hold an approved change that touches the safety
boundary for the person at its merge, go back to the builder with the round's verdict and detail, escalate with a
question, stop, or pause), with the state to go on with. Which paths need the person is `decide.rs`'s too
(`boundary_touched`, from the paths and `.paja/boundary`); a held change escalates with reason `boundary` straight to
the person, and their `approve` lands the held commit on the next run while the branch is still at it (`resume.rs`). It reads no clock, starts nothing,
records nothing and touches no file, and a `forbid` rule in `.paja/structure` holds it to that; each rule of [Review
rounds](landing.md#review-rounds) is a unit test of it. The phases in `mod.rs` run git and the agents and say what
happened, and the loop runs the phase `decide` names, records the round from what it returned, and prints the lines
it left for the person. A resumed run builds its `RunState` from the log and goes through the same `decide`.

`paja run` is Mestari's first graph. It reads the repository's default branch and allowed merge methods once from
`gh repo view`, fetches `origin/<default branch>`, syncs Jono, reads `.paja/checks`, `.paja/structure`, `.paja/high-risk`, `.paja/boundary`, `.paja/models`,
`.paja/ci` and `.paja/open` (see [What a step publishes](#what-a-step-publishes-pajaopen)) from the default branch and
checks them (`.paja/ci` is `required`, the default, with an optional
`wait <minutes>` for CI, or `none` for a repository without CI; with `required` a repository with no GitHub Actions workflow stops the run before it claims
anything, once an item is ready to take, so nothing is claimed on GitHub (with the usage window nearly used, only an
item left active to resume counts, so a pass that pauses with only new items ready skips the check); with `none` landing
skips the CI wait and the pull request body says so), claims the next item of the checkout's repository and creates an
Ahjo environment named `<repo>-<hash>-work-<issue>` (the repository's name and a short hash of `owner/name`, so two
repositories' item #5 never share a worktree, branch or port block) from the default branch (resuming the branch an
earlier run kept). An item started before environments carried the repository's name resumes its old `work-<issue>`
environment when that was made in this checkout, or, once that environment is gone, its `paja/work-<issue>` branch,
which is renamed to the item's own so it is carried over once. The branch is the item's only when the log shows it: the
latest run in an environment named `work-<issue>` is the item's, and no run of the item landed after it. Otherwise, or
when a `work-<issue>` environment still holds it or a worktree has it checked out, the run says so and starts fresh,
keeping the branch. A carried-over branch starts a new builder session, since the old one worked in the old worktree. A
run that stops on an error removes the environment it used, but a `work-<issue>` only when it has no uncommitted
changes, since an older release's park may have kept the builder's edits there; one that belongs to another repository
is never taken, and a hashed name found to belong to another repository stops the run with the `paja env remove <name>`
fix. `paja env create` and the MCP tool refuse names of that shape (and the triage pass's `<repo>-<hash>-triage`, a
plan's `<repo>-<hash>-plan-<issue>`, a talk with Mestari's `<repo>-<hash>-talk-<issue>`, a spec draft's
`<repo>-<hash>-draft`, a survey's `<repo>-<hash>-survey`, and the old `work-<issue>` and `plan-<issue>`), so Paja
never reuses, resets or removes an
environment a person made.
A mistake in that configuration stops the pass before it claims anything, with an error naming the file and line, so one
fix on the default branch is all it takes. That holds even when the queue is empty: the pass reports the error, not
`idle`. A `--every` loop reports it and tries again after its wait. For its whole life a `paja run` also holds a shared
OS file lock, `runs/<owner>@<name>@any.lock`, the repository's run marker: a factory and its workers, or runs on different
items, hold it together, and it covers the gaps no item's lock does (a loop sleeping between items, a run still
starting). `Home::repo_run_held` probes it with a brief exclusive try, so Desk can tell that some run is going;
`Home::hold_repo_run` waits out such a probe for a few seconds before giving up. While it works on an item the run holds
an OS file lock, `runs/<owner>@<name>@<issue>.lock` in the home, which the operating system releases however the process
ends. An
item a `paja run` claimed (its status change carries `"run": true`) that is still `active` while its lock is free was
left by a run that stopped (Ctrl-C, a closed terminal, a reboot): the next pass resumes it first, in its environment,
and says so on stderr. The resumed run goes on in the round that was cut off ("resuming #5 in round 2: the review of
abc1234 was interrupted"), never past the round limit counted across all runs of the item (`MAX_ROUNDS`, plus a round
for each that went back for a conflict with the default branch, up to three). When the environment or its
branch is gone, the item starts again on a new branch with a build, but in the round it had reached ("resuming #5 in
round 2 on a new branch"), so the rounds already spent still count toward the cap. It rebuilds where it stood from every
run event of the item since it was last queued, claimed or answered, not only the last run's, so an item interrupted
again before it records a round keeps its round count and blockers: the round, the feedback for the builder, and the
reviewed commit, blockers and follow-ups the next review narrows itself to. When the checks passed on the branch's HEAD
(`run.checked`, with the default branch tip they ran against) and the worktree is clean, with no index flags, it skips
the build; if the default branch is also unchanged it skips the checks too and goes straight to the review, whose
reviewers are told of a check that passed only when repeated (`run.checked`'s `repeated`, see `landing.md`). When every
reviewer had already approved that very commit (a run stopped waiting for the turn to land, or in the CI wait), and as
many reviewers as the change needs now, it skips the review as well ("resuming #5 in round 1: the review approved
abc1234, which was waiting to land") and goes on to land with the findings that review approved with. If the default
branch moved, Paja merges it in and runs the checks again first, as at the turn to land: checks that fail, or a
conflict, go back to the builder as having come after the review, and the fix is reviewed in full. Any other state
builds and checks again. Items claimed with `paja work claim` are never taken over. Agents, Vasara's checks, git
and gh run in process groups of their own (Unix: a new process group; Windows: `CREATE_NEW_PROCESS_GROUP`), so the
terminal's Ctrl-C reaches only `paja`. The first Ctrl-C stops the run at the next step boundary (before a round's build,
the checks or the review; a change both reviewers passed still lands): the round's steps are recorded with verdict
`stopped`, the item stays active for the next run, and the run reports `{"outcome": "stopped"}`; `--every` stops its
loop too. Any error after a Ctrl-C ends the same way rather than parking the item, unless the repository was tampered
with. A second Ctrl-C ends the running agent or check with every process it started and stops at once. A program that
starts `paja run` without a terminal (Paja Desk) passes `--stop-on-stdin` and writes a `stop` or `stop now` line to its
stdin instead, which counts as the first or second Ctrl-C on every platform (the first stop's message then names
`stop now`, not a second Ctrl-C); stdin closing leaves the run going. A stdout nobody reads any more (that program
exited) loses the report but not the run: Paja doesn't panic on it, and the exit code still says how the run ended.

`paja run --every M --workers N` runs a factory of workers (`crates/paja/src/mestari/pool.rs`). One process holds
`runs/<owner>@<name>@pool.lock`, so a repository has one factory, and keeps up to N workers busy. Each worker is a `paja run
--item <issue>` of its own, in its own Ahjo environment, that skips the sync; the factory syncs Jono for all of them, at the
start, after a worker finishes and every M minutes while a worker is free. Every tick (half a second) it reads the worker
count, the latest `pool.workers` event (`repo`, `workers`), and hands each free worker the next item a run could take
(`jono::runnable`: items a stopped run left active first, then ready ones, never one a live run holds). `paja factory
workers <N>` records a new count, which the running factory reads on its next tick: a higher one starts workers then, and a
lower one lets running items finish and starts none until the busy workers are under it. An item whose worker ended on an
error waits for the next timed sync or a new factory run, as `--every` waits after a failed pass; `paja factory status`
gives that as the item's reason for waiting, with the run's error and what to do (fix it, `paja run --check`, then
stop and start the factory), and keeps giving it after the sync, since the log doesn't record the sync, so the item may
then be waiting only for a free worker. The factory records `pool.started` (`repo`, `workers`, `pid`), `pool.worker` (`repo`,
`worker`, `number`, `stage`, `step`) for every step a worker's run starts (`stage` is `starting`, `build`, `checks`,
`review`, `land`, then `done` with the run's `outcome`, and its `error` when the outcome is `error`) and
`pool.stopped`; `paja factory status` and its MCP tool `pool_status` rebuild the factory from them and the lock alone: its
`state` is `running` only while a live factory holds `runs/<repo>@pool.lock` and no `pool.stopped` follows the latest
`pool.started`, so a factory that was killed, which records no `pool.stopped`, reads as stopped and shows no busy workers.
Ctrl-C or a `stop` line stops admitting and is passed on to every worker's run, which finishes its step as one run does;
the factory stops when the workers have. A tamper stop any worker's run records (`run.tampered` for the checkout) is seen on
the next tick: every worker is told `stop now`, none starts, and the factory ends with the tamper error, as `--every` would.
A factory that ends on any other error stops its workers the same way first, and ends a worker's run still going 30 seconds
after `stop now`, so a stuck run can't hang the factory. Workers fetch in the same checkout at once, so a run reads the
default branch's tip from a ref of its own fetch (`refs/paja/fetch/...`, deleted right after), never from `FETCH_HEAD`
or `origin/<branch>`, which every fetch there writes; `origin/<branch>` is then moved to that tip, as a plain fetch
would, also back after a force-push. The fetches in a checkout take turns (`paja-fetch.lock` in its git directory),
so the last to move it is the newest; a fetch that waited a minute for the lock goes ahead without it, and then never
moves it back onto a commit it holds. A fetch ref a killed run left behind is deleted by the first fetch in that
checkout once it is over an hour old.

Changes land one at a time per repository, each on the latest default branch, whether from a factory's workers or from runs
started apart. A run whose reviewers say `land` first takes the repository's turn to land,
`runs/<owner>@<name>@land.lock`, under the home lock (`land::land_turn`), recording `run.merging` (`repo`, `number`,
`round`) while another run holds it and `run.landing` once it has it (logs written before these were renamed call them
`pool.merging` and `pool.landing`, and are read the same); it holds the turn through the push, the pull request, CI and
the merge, and lets go when the change lands or goes back to its builder. Turns go in the order runs began to wait, a
factory's workers and single runs alike (`paja factory status` lists a factory's workers in that order): a run takes a free turn only
when no other run of the repository still waiting has a `run.merging` older than its own, as its item's latest
`run.started`, `run.merging`, `run.landing`, `run.round` or `run.landed` shows. A run still waits while it holds its
item's merging lock, `runs/<owner>@<name>@<number>@merging.lock`, taken with its `run.merging` and let go when it takes
the turn or stops waiting, so a `run.merging` left by a run that stopped or died holds no one up. A run back from its
builder after a conflict or failed checks at the turn waits again from the back. With the turn it merges the latest
default branch in again: when that branch moved on while it waited, Vasara's checks run again on the merge commit, and
only that commit lands. A conflict, or checks that fail on it, sends the item back to its builder for another round
(`conflict` or `checks_failed`) within the round limit, which a conflict raises by a round (up to three), and the
next review reads the whole change. A factory admits an
item to a worker only when the files it will touch don't overlap a running item's (`crates/paja/src/mestari/plan.rs`); the choice of which
items to admit and which to plan is made in `crates/paja/src/mestari/pool/admit.rs`.
Before a worker starts it, the factory plans the item in a `paja factory plan <number>` of its own, so its ticks go on
meanwhile, recorded as `pool.planning`. With a worker free, it runs at most as many plans at once as there are free workers.
With every worker busy, it looks every 5 seconds and plans ahead, in queue order, until the first items a freed worker could
take, as many as the factory has workers, have a plan ready or on its way, so the next worker to free has its plan waiting. An
item that would still wait whichever one worker ends (two running workers block it: an overlap or a failed plan) isn't one
of them. An item that one worker blocks counts, though another worker may end first, and that worker then plans its next item
itself. A look scans at most twice as many items as the factory has workers, no more plans run at once than the factory has
workers, and none are planned ahead while `factory workers` shrinks the factory. Planning ahead reads the queue as last synced,
since a busy factory doesn't sync, and a failed plan is retried only after a timed sync, which waits for a free worker. In a
plan, the item's `Touches:` line names the paths when it has one (`source: spec`; the words `and`, `or`, `none` and
`nothing` and a sentence's punctuation are skipped, though a bracket pair inside a path such as `src/app/(auth)/` stays,
and `.` or a path with a `..` part is the whole repository, `./`), else a short read-only agent on the `plan` role, in
an environment of the default branch under the deny-list hook, lists them (`source: plan`). It is told to list the files
the change must edit or create (an entry point it must add to, and what the repository's instructions require,
included), not ones it only reads or that only might change, since every extra path holds other work back. That
environment is `<repo>-<hash>-plan-<issue>`, so two repositories sharing a home never plan in one checkout; one of that
name made from another repository stops the plan with the `paja env remove <name>` fix, and an older release's
`plan-<issue>` of this repository, left by a killed plan, is removed with its branch. A plan holds an OS lock for its
item (`runs/<owner>@<name>@plan-<issue>.lock`), so a second `paja factory plan` of the item while one runs is refused
within a second and records nothing. A factory that finds the lock held (a plan started by hand) starts no planner of its
own, records `pool.planning`, says so, counts the item as being planned (it takes one of the factory's planning slots), and
admits it on the plan that one records, if that is a plan of the item's text as it is now; after 10 minutes it stops
waiting and the plan fails. A planner of the factory's refused because a plan started by hand took the lock just after the
factory looked waits the same way. An item that leaves the queue meanwhile is no longer waited for. The factory looks only
when it is about to plan an item: one that already has a plan can be admitted on it while a plan started by hand
re-plans it. The plan, `pool.planned` (`repo`, `number`, `paths`, `source`, `high_risk`, and `basis`, a fingerprint of
the item's title and text as the plan read them, which a plan that failed after reading the item has too), holds while
the item's title and text are what it read: once a sync records them changed (say an edited `Touches:` line, even one
recorded while the plan ran), the item is planned again when it is next about to be admitted, and a change of only its
link or priority keeps the plan. A later factory run reuses it, as it does a plan made by hand before the factory started, and
so does a reopened item whose text is unchanged; a failed plan, or an older release's plan with no `basis`, holds only
for the factory run that made it, and until its item's text changes. The factory judges each waiting plan's `high_risk` (which
`pool.admitted` records) again by main's `.paja/high-risk` as it reads it at its start and after each sync, from the
commit of main's tip that sync fetched (the commit, not a ref that could have moved since), keeping the list read last,
or before any read worked the plan's own judgement, while it can't read it, so a plan made before the list changed is
recorded by the list as it is. Each list that differs from the one it read last is recorded as `pool.high_risk` (`repo`,
`base`, the commit read, and `paths`), and `paja factory status` judges the plans by the latest one, as the factory does. Two
plans overlap when they name the same path or one holds the other (`src/` and `src/a.rs`). Being high risk (a path under
`.paja/high-risk`, or a directory holding one) doesn't make two plans overlap: two high-risk items that touch different
files run side by side, since each is reviewed on its own and the land turn re-runs Vasara's checks on each on the
latest main; no reviewer reads the two together, which is the price of running them at once. A running worker also holds
the files its change has touched: every path a `run.changed` of its item since the worker started names, and the latest
one from before it, since a resumed item keeps its branch; a waiting item likewise holds its latest `run.changed`'s
files, so it waits for a worker editing one of them. A round records `run.changed` once its checks pass, so a file the
change edits beyond its plan is held from then on, not before. So an item whose plan names a file a worker went on to edit
waits for that worker (`overlaps #5: src/b.rs`), in the factory and in `paja factory status`, whose worker `paths` include those
files. A plan that failed (`source: failed`, with its `error`) overlaps everything, so its item runs only in an
otherwise idle factory, unless it is planned again: after the next timed sync, once per factory run. The factory takes items in
queue order and admits one only once every item before it has a plan, so a plan that finishes first never puts a later
item ahead; it skips one that overlaps a busy worker's plan, or one admitted in the same tick, and admits the next that
doesn't, recording `pool.admitted` (`repo`, `number`, `worker`, `paths`, `source`, `high_risk`, and the failed plan's
`error`). Each round records the paths its change touches as `run.changed`; when a worker ends, the paths outside its plan
are recorded as `pool.drift` (`outside`, `admitted`), so the planner's accuracy can be measured. The worker is never
stopped for it; the paths it touched only keep other items off them while it runs, and while its item waits to resume on
its branch; `pool.admitted` and `pool.drift` keep the plan's own `paths`. `paja factory status` shows each worker's `paths`
and each waiting item's `paths` and why it waits (`overlaps #5: src/a.rs`, `planning which files it touches`).

The factory also admits another item only when the sandbox's disk has room for one more build: `BUILD_ROOM` (4 GB, in
`mestari/decide/disk.rs`) of free space per item it starts (`pool/admit.rs`'s `disk_allows`), once a `BUILD_ROOM` is set
aside for each worker started in the last `BUILD_WARM_UP` (15 minutes), whose build doesn't show on the disk yet. It
reads the free space (`Sandbox::free_space`, a `df`, never a `du`) of the repository's sandbox the workers run in,
looked up without starting or setting it up (`sandbox::running`), only while an item is queued and a worker is free, and
at most every 10 seconds, keeping the last reading in between (`pool/disk.rs`). A factory with no item running still
admits one, after pruning what is safe to remove when the disk has no room (so at most every 10 seconds too), so it never
stands still. Where the disk isn't Paja's to keep clear (no sandbox, or none started yet), nothing is held back. When
the factory begins or stops holding queued items back for space it records `pool.disk` (`repo`, `waits`, `free`,
`needed`), and while the latest one since the factory started `waits`, `paja factory status` and Paja Desk say each such
item waits for disk space, with the free and the needed space.

A planner runs in a process group of its own, so a terminal's Ctrl-C reaches only the factory, and any interrupt a
planner does get (a Ctrl-Break on Windows, a hangup) stops it at once. One still going after 10 minutes is ended and
its plan fails. Then, and on every planner when the factory stops, the factory writes `stop now` to the planner's `paja
factory plan --stop-on-stdin`. That ends the planning agent with every process it started and records no plan, so the
factory's own reason stands. If a planner is still running 5 seconds later, the factory kills it (on Windows with every
process it started), and it never waits on one while it runs workers. A planner whose stdin closes, because its factory
is gone, stops the same way.

`paja factory status` shows the worker holding the turn (`landing`) and the merging queue (`merging`, longest waiting first),
from each worker's latest `run.merging`, `run.landing`, `run.round` or `run.landed`.

`pool::status` carries everything a live dashboard shows, all replayed from the log and the same through the CLI, the
MCP tool and Paja Desk, which only draws it. Each worker has `round` (1 up to the eight rounds a change can get: the review round, from `run.step` and the
`next` of a `run.round` that goes on), `admitted_ms` (its `pool.admitted`), `tokens` (input, output and cache of the
item's finished rounds, counted as `paja usage` does, plus what its round under way spent so far) next to `spent_usd`
and `uncosted_tokens` (the part of `tokens` whose cost isn't in `spent_usd` yet), `area` (the longest directory its `paths`
share, else the first path's top folder, empty without paths) and, in `review`, `reviews`: one `pending`, `pass` or
`block` per reviewer of the round, from the `reviewers` of the review's `run.step` and each `run.reviewed` (`round`,
`reviewer`, `verdict`). A waiting item has an `area` too. The factory has `tokens`, `spent_usd` and `uncosted_tokens`,
counting its busy workers' rounds under way too, `out` (the latest
five items that left a worker, newest first: `number`, `title`, `outcome` and `ts_ms`; the outcome is `landed`, `held`
for an escalation, `failed` for a run that errored, or `retired` for an item closed without landing, from the worker's
`done`), `retired_since_start` (the `failed` and `retired` exits since the factory started), `landed_last_day` (the
repository's landings in the last 24 hours, running or not; `landed` keeps only the latest five), `target`, 1 for a
repository that never recorded a worker count, and `envs`: the repository's Ahjo environments Paja made, oldest first
(`name`, `kind` `work`, `plan` or `triage`, the item's `number`, `port_base`, `port_count`, `created_ms`), those whose
name is the one Paja gives that repository's environment of that kind. `run.checked` records `checks_passed` and
`structure` (`over` and `inherited`, the counts of findings, files over budget and `forbid` rules, the structure check failed and let pass) and
`run.landed` the `checks_passed` and `merge_commit` of the change, on new events only.

`paja factory board` (`mestari::board`, the `pool_board` MCP tool, Paja Desk's board) puts every work item of the
repository on a card in the column of its state, replayed from the log with the factory rebuilt as `pool::status` does:
`backlog` (open queued items held back by something other than a worker, with `blocked` saying what, from the waiting
item's `why`, and items set `waiting`), `ready` (waiting only for a free worker, or for a factory to run them), `needs_you`
(open escalated items, with `needs_you_closed` holding those whose issue was closed, which Desk folds under the column
and doesn't count), `running` (active items and those on a worker, by worker, with `worker` and `stage`: the worker's
stage, or `fix` for its fix step, else the stage in progress) and `done` (landed items, newest landing first, the
latest 30, with `done_total` counting them all). A card has `number`, `title`, `url`, `cost_usd` and `tokens` (the
item's `usage`, every run), `started_ms` (its first `run.started`), `landed_ms`, `took_ms` (from one to the other) and
`stages`, from the item's latest run: `plan` (`now` while its latest `pool.planning` has no `pool.planned` after it,
else `done` once planned or run), then per round each segment a `run.step` opened (`build` or `fix`, `checks`, the
round's reviewers as one `review`, `ci` and the merge as one `land`), each `done`, or `now` for an active item's step
whose round isn't recorded yet. A `run.round` marks one `failed`: `review` for a verdict with `changes` or
`escalate`, `checks` for `checks_failed` and `structure`, `land` for `ci_failed` and for a `conflict` after the round was approved,
otherwise the round's last segment (`stopped` and `usage_limit` leave it `todo`, as the step is taken up again). The
rest of the round's `build`, `checks`, `review`, `land` follow as `todo` unless it failed; an item no run started has
all five `todo`. Beside the columns: `spend.today` and `spend.yesterday` (UTC dates, as `paja usage`: `cost_usd`,
`input_tokens` with cache reads and writes, `output_tokens` and `steps` of the repository's `run.round`,
`run.arbitrated` and `work.discussed` steps that day), `windows` (the usage windows the latest step that named any
reported, not yet reset, each `session` or `weekly` as the usage limits judge them), `factories` (one per worker up to the
worker count or the highest busy worker: `up` while a running factory keeps it, the item and stage it is on, and `activity`,
twelve five-minute slots of the last hour, oldest first, true where a `pool.worker` span from an item's start to its
`done`, the factory's stop or its next start overlaps) and `feed` (the latest 40 `work.imported` and `work.status`
changes, newest first, with `from`, the status before, null for an import, and `to`).

`paja kaava` (and the `kaava` MCP tool) says what every agent of a repository works from: the harness files `paja run`
reads from the default branch, all read from one commit of it as last fetched (`paja run` fetches before each item). It
gives `commit` and `branch`, then `files` (`CLAUDE.md`, the standard's `checks`, `high-risk`, `boundary` and
`structure`, `.paja/models`, the standard's `commands` and `protected`, `.paja/labels`, `.paja/queue`, `.paja/ci`,
`.paja/notify` and `.paja/setup`, each with `present` and `entries`; a missing file means Paja's defaults). The
standard's files come from one `leima::kaava::read` of that commit, so each `path` is in the folder it was read from
(`.leima/` or `.paja/`) and its `entries` are what the reader made of it (the commands, rules, names or prefixes); a
standard that can't be read is an error naming the file. Paja's own files count their lines that aren't blank or `#`
comments, every non-blank line for `CLAUDE.md` and the roles for `.paja/models`. Then `roles`, each role `.paja/models`
names with its model (the `max-turns`, `window` and `fallback` lines and roles Paja doesn't know are left out), `limits`
(`session` and `weekly`, the usage limits in percent a run of the repository stops at: Paja's `session-limit` and
`weekly-limit` settings, else the `window` lines of `.paja/models`, else 90 and 95, as `Models::window_shares` judges)
and `boundary`, the standard's boundary prefixes, whose changes land only once the person approves them. It only reads,
and checks nothing: `paja run --check` and `paja run` do. Without a default branch every file is a default, unless the
checkout has an origin remote, which is an error that says what to fetch.

Then, for at most five rounds (one more for each round that goes back for a conflict with the default branch, up to
three more):

1. A headless `claude -p` builder implements the issue and commits. It may use only file tools, local git and the programs `.paja/commands` lists (`cargo` by default).
   Its prompt (`builder.rs`) starts with a design step: before writing, it finds the module that owns what the issue
   changes and puts the change there, behind that module's interface, with deciding code kept apart from processes,
   files, network and clock, and no structure the change doesn't need. When the change doesn't fit, it makes room
   first: commits that reshape the code with behaviour unchanged and the checks passing, then the change, in the same
   pull request. A project with `.paja/structure` on its default branch is told Vasara checks those rules too. When
   making room is bigger than the change, the builder asks with `PAJA-QUESTION:` (below), recommending a preparatory
   issue this one should depend on, since that is a question of scope. The prompt also carries Paja's ten design rules
   (`design.rs`) and its rules for agents (no edit to a failing test it fixes, no secrets, errors that say what to
   do, slow tests kept out of the everyday checks, no hours of machine time on one change), so a project's `CLAUDE.md`
   needn't. Both arbiters' prompts carry the rules for agents too, so an answer they give the builder keeps them.
   A fix round (after failed checks, a `changes` verdict or a round with no commits) resumes the builder's own
   session from earlier in the same run with `--resume <session_id>` and sends only the feedback, so it keeps what it
   learned and its earlier turns come from the prompt cache. It runs with the same flags and hook as any session.
   Mestari names every fresh builder session itself (`--session-id <uuid>`) and records it as a `run.step_started`
   event (item, round, role, session id, branch) under the home lock before the session starts, so a session that is
   killed before it prints a result (Ctrl-C, the usage window running out) can still be resumed. The first build of a
   later run resumes the item's last recorded builder session the same way, with a short prompt instead of the issue,
   when the run resumes an interrupted item ("Your earlier session was interrupted. Check `git status` and `git log`,
   finish the issue, and commit.") or runs it again after an answer recorded since that session started, the person's
   (`paja work answer`) or the arbiter's, whether the run before escalated or was stopped and answered by hand (the
   question and answer, that the answer wins over what the session was doing, and "Continue with that."). That needs
   the work still on its `paja/<environment>` branch: an environment made again from the default branch starts fresh,
   and so does a session whose work was thrown away because the hook never ran (recorded as
   `run.step_discarded`). In the sandbox the transcript must still be in the sandbox's home; if it isn't, the run says
   so on stderr and starts fresh. A resumed step's spend is only its own share: the recorded steps of that session
   come off Claude Code's running totals, or none do when none were recorded. When
   there is no session to resume or resuming fails, it starts a
   fresh session with the whole issue and says so in a progress line; the failed attempt's spend is recorded as a
   step of its own. A resume that fails on a refused sign-in (401, 403) is not retried, since a fresh session would
   fail the same way: the run stops with an error that says what to do, and that attempt's spend is recorded too. A
   usage or rate limit (`api_error_status` 429) is handled the same for every step, build, resume or review: see
   "Usage limit" below. Reviewers never resume: each review is a fresh session reading cold.
   A resumed step records `resumed: true` and only its own share of the session's running `total_cost_usd` and
   `modelUsage`. When the issue leaves a decision only the person can make, the builder commits
   nothing and puts a line starting `PAJA-QUESTION:` in its final message (the first such line counts, and the
   question runs to the end of the message), followed by the question, the options and its recommendation. Mestari
   then escalates at once with that question: no checks run and no more rounds are spent, and the round is recorded
   with verdict `question`. Commits the builder made stay on the branch for the next run; uncommitted edits are
   dropped. Every escalation question, the builder's and a reviewer's alike, is redacted, has its mentions, code
   fences and comment markers made inert, and has its middle cut (marked "(cut short)") if it runs past 20,000
   characters (`QUOTED_CHARS`), before it goes on the issue.
   **Problems with the environment.** Every agent (builder, reviewers, planner, arbiters and the talk with Mestari,
   spec writer, triage, Huolto's look, compare and propose, the interview and `init`'s agents) is told, in one sentence
   (`problems.rs`'s `report_problems`), how to report something in its environment that is broken or missing and
   stands in its way (a tool, a file, a permission, a check): a free-text agent with a line of its final message
   starting `PAJA-PROBLEM:` (`problems_in` reads them, one per line; the word mid-sentence is no report), one that
   answers in a schema in an optional list of strings, `problems` (`environment_problems` for Huolto, whose
   `problems` are design problems).   It is not for questions about the issue nor findings about the change, and it changes no verdict: the round goes on
   as it would have. Mestari (`problems.rs`) records each report as `run.problem` (`repo`, `number`, `round`, `role`,
   `reviewer`, `text`, cut at 2,000 characters); `number` and `round` are left out for an agent outside an item's
   run (`repo` too for the interview and a new project), and Posti sends one notice per such session. Each step's spend (`run.round`'s `steps`) also carries `refused`, the
   program (or tool) of each call the deny-list hook refused in that session, read from the stream where the hook's
   `Blocked by Paja's deny-list` result reaches it (`agent/stream.rs`); three or more in one step are recorded as a
   `run.problem` of Mestari's own naming the programs, as is a check command that failed once and passed when Vasara
   ran it again on the same commit (`landing.md`). The first `run.problem` of a run sends one Posti notice
   (`problem`), which names the item and round but not the report, since a push leaves the machine. The run record
   lists each report under its step, the board marks the item's card while its latest run has one and its feed shows
   it, and `paja run --check` warns (Mestari `reported problems`) when the same first line, trimmed and
   lower-cased, was reported by two or more runs in the last week, quoting that line. A report is the agent's words:
   Paja shows it and never acts on it.
2. Vasara first judges the commit by its structure rules (below), which read only the committed tree and take moments;
   a failure there ends the checks with verdict `structure`, and no command runs. Once the structure passes, Vasara
   runs each command in `.paja/checks`, read from the default branch. A failed command that left the tree as it was
   runs once more on the same commit (`landing.md`), and checks that failed on a full sandbox disk run again after a
   prune or a wait for space, never going to the builder (`landing.md`). A failure goes back to the builder, its
   feedback the failing command and the end of what it printed, at most 8,000 bytes: the end of stdout and the end of
   stderr, each cut to half of that so neither pushes the other out (a test runner names the failing test on one and
   logs on the other), a stream that needs less leaving the rest to the other, both labelled when both have text,
   never a split character and nothing parsed from any runner's output; a failed Huolto `measure command` reports the
   same. A check run that changed the worktree, its index or its commits goes back to the builder too, once they are
   put back. The checks start from
   a fresh index, so the only assume-unchanged or skip-worktree flags left are the ones git itself puts back (sparse
   checkout's, or the owner's `core.ignoreStat`); a check run that changes those flags changed the index. When the
   branch itself left files hidden behind such flags (flags the rebuilt index doesn't put back), the rebuild drops any
   uncommitted edits behind them, so the round goes back to the builder at once, with verdict `index_flags` and feedback
   naming the files, before any check runs. In a sparse checkout, putting the worktree back also writes a file a check
   left at a tracked path outside the cone back as committed and lets sparse checkout remove it again (as discarding a
   round's work does), and a change that touches files outside the cone, which the checks never build or run, gets a
   warning on stderr and the files under `outside_cone` on the round's `checks` step. A file the change deletes outside
   the cone isn't in the rebuilt index, so it isn't named.

   Before the commands, Vasara runs its structure check (Leima's `structure.rs`, `structure/forbid.rs` for `forbid`
   rules and `structure/tree.rs` for reading git; the path globs are `kaava/glob.rs`) on the commit it checked, against
   the default branch tip. `.paja/structure`, read from the default branch like `.paja/checks` (a missing file means no
   rules), holds one rule per line, `#` comments, of three forms. Globs are from the top of the tree, with `*` and `?`
   within a folder and `**` for any number of folders.

   - `file-lines <most lines> <path glob> [<path glob>...]`: the first glob that matches a file decides its budget.
     Only regular files git tracks are counted, every line as it is, tests and comments included. A file over its
     budget fails when it is new on the branch, was within the budget on the default branch, or is longer than it was
     there; a file already over on the default branch that didn't grow passes and is `inherited`.
   - `forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>`: counts the lines the regex matches, a
     line at a time, in the tracked files the first glob matches and no `!` glob does (a regex that starts with `!` is
     written `[!]…`). The rule fails when the count over the whole tree is higher on the branch than on the default
     branch; a count that is the same or lower passes, and one above zero that didn't rise is `inherited`. The count is
     per rule, not per file, so a line moved between files changes nothing. The text after the first `--` that stands
     on its own is required: it is the fix the builder is told. Rules like this keep a module from depending on one
     above it (`crate::mestari` in `jono.rs`), keep the outside world at the edge (`std::env::var` outside
     `platform.rs`), and keep lints switched on (`#\[(allow|expect)\(`). A regex is crude on purpose: it can't see an
     import spread over lines, and a comment can fool it, but it needs no parser and works for any language; where it
     is too weak, the reviewer still holds the rule. A change that needs one more matching line for a good reason is
     settled by the arbiters, with a second arbiter's look, and the count is raised by landing a change to
     `.paja/structure`.
   - `skip-from <regex>`, at most one line: in every file, the lines from the first one the regex matches to the end
     are left out of every `forbid` count (`^#\[cfg\(test\)\]`: a file's own tests). Budgets still count them.

   A line Paja can't read (an unknown rule, a regex that doesn't compile, a `forbid` without `--` and a fix, a second
   `skip-from`) is an error naming the file and line, and stops the pass before it claims anything. The judgement is a
   pure function of the rules and the two commits' files. A failure goes back to the builder like failed checks, with
   verdict `structure` and feedback naming each file, its budget and its size on the default branch and now, and
   saying to split it by responsibility (rule 6 of `canon.md`), not to trim lines; and each failed `forbid` rule, its
   fix, its count on the default branch and now, and each added line it matches (path and line number, at most twenty).
   That feedback, and a review's `changes` feedback whose blockers name a design rule, ends with "Fix the shape, not
   the symptom: split by responsibility, don't trim lines or move code to hide it."
   A line counts as added when the default branch has no matching line of the same text left over for it, first in
   the same file, then in any file. The check reads git objects only, so no code of the branch runs for it. `paja
   structure [--base <ref>]` and the `structure` MCP tool run the same check on a checkout's HEAD, by the rules on
   `--base` (default: the default branch as last fetched) and against it: `{base, rules, failed, inherited}`, each rule
   `{rule: "file-lines", budget, globs}`, `{rule: "forbid", glob, except, pattern, fix}` or `{rule: "skip-from",
   pattern}`; in `failed` and `inherited` each file over budget `{path, budget, base_lines, lines}` (`base_lines` null
   for a new file) and each `forbid` rule that counts lines `{rule, fix, base_count, count, added: [{path, line}]}`,
   `rule` as `forbid <glob> [!<glob>...] <regex>`; the command exits non-zero when `failed` isn't empty, so CI can run
   it.

   `paja init` (`init.rs`) writes, in one pull request, `.paja/checks`, `.paja/commands`, `.paja/protected`, `.paja/models`,
   `.paja/high-risk`, `.paja/structure`, `.paja/ci` or a workflow, and the "Working with Paja" section of `CLAUDE.md`
   (`init/claude.rs`): how Paja works there and the project's checks, nothing of Paja's rules, which its agents get in
   their prompts (`design.rs`); `--force` takes out the rules an older `paja init` wrote into the section. Its
   `.paja/structure` (`init/shape.rs`) comes from the stacks it found: each stack's shape, kept with its other
   detection data in the built-in table (`init/table.rs`) and found by the stack's manifest whether the agent or the
   table proposed the stack, gives a loose `file-lines` budget for its source files, a `forbid` rule per suppression
   comment and extension, and a `skip-from` where the stack keeps tests in the source file; with no known stack, a
   `file-lines 1000 src/**` line and a comment saying what to fill in. Before pushing, `paja init` judges its own
   commit by those rules against the default branch, as Mestari will: every rule must pass by the ratchet, and what
   they inherit (files over budget, suppression lines counted) goes in the pull request and the report's `structure`.
   The `--new` skeletons also set the linter's limits on function length, parameter count and complexity; on an
   existing project the pull request names those limits and changes no linter configuration. `--force` on a project
   already set up adds only the files and the section parts the default branch lacks. `paja run --check` warns under
   Vasara (`structure`) when the default branch has no `.paja/structure`.

   A new project is planned before it is made, by Mestari's planning interview (`mestari/interview.rs`): `paja project
   start | answer | show | make` and the MCP tools `project_start`, `project_answer`, `project_show`, `project_make` and
   `project_unconnected`, which return the same JSON; `paja init --new` without `--stack` on a terminal runs them in a
   loop, and Desk's New project steps through them. The interview is a tree of open decisions, kept only in the event
   log (`interview.started`, `interview.asked`, `interview.answered`, `interview.planned`, `interview.made`,
   `interview.filed`, `interview.plan_filed`, `interview.connected`) and replayed into `interview/tree.rs`'s `Tree`, one interview per project
   folder and name, each written under the home lock. What happens next (ask a round, settle the rest by Mestari's
   recommendations, write the plan) is the pure `tree::next`, tested without an agent. A round asks at most six product,
   intent and preference questions that can be asked now (a preference question names one of the plan's few parts: its
   language, framework or engine, data store or where it runs; the tree keeps at most four, `MAX_STACKS`, over the
   interview and drops the rest; it offers the technologies that fit the part, Mestari's choice recommended and `No
   preference` last; sub-systems of a framework or engine, libraries, test tools and versions are Mestari's own; both prompts have Mestari weigh each
   dependency: one only where it saves more than it costs to keep, the standard library or plain code where they do the
   job, and then a widely used, maintained package, never a little-known one), each with Mestari's recommended answer;
   what the person's spec answers is settled from it, with the line used; after round eight, or when the person asks,
   the rest take the recommendations, marked as Mestari's. Each round and the plan is one fresh session on the
   `interview` role (opus unless `.paja/models` or Settings say otherwise) with no tools and no repository
   (`Access::Prompt`), given the person's words, their spec as fenced inert data (at most 60,000 characters) and the
   tree, and answering by JSON schema (`interview/prompt.rs`); usage limits hold as for every agent. The plan is the
   problem, who uses it, v1 stories, what is left out, every decision with who made it, the stacks (the languages and
   frameworks only, at most four, which the skeleton is made for; `init` makes each a usable `--stack` name before it is
   checked, a character a name can't hold, such as a comma or a bracket, becoming a space), the technologies (a short
   name for every one the plan uses, which Desk's Review plan and `docs/plan.md` show; a plan written before them shows
   its stacks) and one to eight milestones (`interview/plan.rs`), each a goal and two to fifteen items, one spec item
   or one pull request's change each, depending on earlier items as `<milestone>.<item>`; a plan recorded with a flat
   `issues` list replays as one milestone. With a spec, the plan maps each of its parts (headings `#` to `####` and the
   first cell of each table body row, found by the pure `interview/coverage.rs`) to an item, out of scope or not built
   and why; `interview/write.rs` sends a plan whose map leaves a part out or names a missing item back once with those
   parts listed, and lists what the second answer still leaves out as Not covered. The person makes it or sends it back with a note (`interview/make.rs`);
   `init/make.rs` then makes the project as `--new` does for the plan's stacks, with `docs/plan.md` (its Milestones
   section lists every item), the spec unchanged as `docs/spec.md` and a "What this is" paragraph opening `CLAUDE.md`.
   The items stay in the log until `paja init --connect`, which files the first milestone's redacted, with the work
   label, to the connected repository only (`init/first_issues.rs`, `interview/milestones.rs`), recording each as
   `interview.filed` (with its milestone; an older event without one is milestone 1) so a second connect files only
   what is missing, then milestone 1's plan update (below), then `interview.connected`. After a run's sync (one-shot, `--every` and the factory alike), once every
   filed issue of the current milestone is closed, the next milestone's items are filed the same way
   (`mestari/sync/next_milestone.rs`), then a work issue carrying `docs/plan.md`'s Milestones section with their
   numbers, which Mestari builds, reviews and lands like any docs change, recorded as `interview.plan_filed`; a
   milestone is filed once its items and that issue are, so a run after a failure files only what is missing.
   Nothing waits for the person. A made project with no checkout recorded in its folder (connected or not) is unconnected
   (`interview/filing.rs`'s `unconnected`, `paja project unconnected`), and Desk's Repositories lists it until it is
   added (a sync in its folder). Nothing reaches GitHub before Connect, and Paja never creates the repository. `paja
   init --new <name> --stack <stack>` still skips planning.

   `paja run` (and Desk's Start, which starts it) on a repository whose default branch has no `.paja/checks` sets it
   up first (`init/start.rs`, called from `main.rs` before the pass or the factory, never by a factory's worker): it opens
   the setup pull request as `paja init` does, or takes up the open one from this repository's `paja/init` (a fork's
   branch of that name never counts), refuses one that changes anything but what the setup writes, waits for its CI
   with landing's own wait (`mestari/land/ci.rs`, an hour at most; skipped only when neither the repository nor the
   pull request has a workflow), and merges it with the repository's merge method, pinned to the commit judged
   (`Forge::merge_at`). Starting the run is the person's go-ahead, so no reviewer reads it; on a terminal the person
   is asked first, a run nobody confirms sets up only where its agents may run and not while a usage window is used
   up (the rules every run follows), a setup whose `.paja/checks` has no command is never merged, and a setup that
   stops sends Posti's notice when nobody confirmed the run. `paja run --check` reports the
   missing setup as one warning (Vasara, `setup`, and `set_up: false`) and leaves out the checks the setup takes care
   of. A `paja/init` with no open pull request is left over and is replaced under a lease, by `paja init` too.
3. A fresh reviewer agent reads `git diff <default branch>...HEAD` cold against the issue and `CLAUDE.md` as it is
   on the default branch, and
   answers `land`, `changes` (blockers) or `escalate`, plus other findings that Mestari sends back to the builder as the
   next round's feedback (no follow-up issue is filed; see `landing.md`). A later round's reviewer judges only the fix for the earlier
   blockers, except on high-risk changes. It may read, run cargo and use read-only git, and changes nothing. Its
   prompt names the commit Vasara's checks passed at, which the run loop passes in and the review refuses to judge
   if `HEAD` has moved from it, and tells it not to re-run formatting, lints or the full test suite; to probe a
   behaviour it runs one named test or the CLI, with long output piped through `tail` or `grep`. A change touching a
   path in `.paja/high-risk` (read from the default branch) gets two reviewers, who must agree; a split is escalated.
   An entry matches as a prefix, and an entry that is a single name (`.cargo/`, `CLAUDE.md`) also matches that name,
   or the name with an extension, at any depth, in any letter case.

Each agent runs on the model `.paja/models` names for its role, read from the default branch like the checks, so a
change can't pick the models that judge it. One line per role, `role model [effort]`, with `#` comment lines: `build`
(the first build round), `fix` (later build rounds), `review` (the first full review), `re-review` (a normal-risk review
of only the fix), `review-2` (the second high-risk reviewer), `triage` (`paja triage`), `survey` (`paja survey`),
`plan` (the factory's planner), `arbiter` (the read-only agent that settles an escalation before it reaches the person, on the `review`
model when it has no line; see `landing.md`) and `init` (`paja init`'s detection agent: it reads the default branch
under the read-only deny-list hook and proposes the stacks, checks, commands and environment, and `paja init` keeps only
what files on the default branch back up; it also runs from a checkout that is not yet set up, so it reads
`.paja/models` from there when the file exists and otherwise runs on the account's default). Mestari passes `--model`
and, when given, `--effort`; a role with no line passes neither and runs on the account's default. A `fallback <model>`
line adds `--fallback-model` (left out where it is the role's own model), so a busy model doesn't fail the round. A line
naming a role this Paja doesn't know is skipped with a warning on stderr, so a factory whose binary is older than main's
file keeps going, and `paja run --check` names each skipped role as a `models` warning, where an unattended factory's
stderr would not. Posti tells of each skipped role once per repository (one `skipped_role` notice for the roles a pass
finds new, each quoted and escaped, cut at 64 characters, ten at most and the rest counted), so an unattended factory's
person hears of it without running `paja run --check`. A notice that was tried counts, delivered or not, and Posti's
lock for the repository, held from reading the log until the notice is recorded, keeps a factory's workers starting together
from each sending it. An unknown effort or a malformed line stops the run with an error naming the line. Each recorded
step names its `role` and `model`, and the `fallback` it was given; `fell_back: true` marks a step the fallback model
spent something in (its name, or an alias such as `sonnet`, matches a model in `modelUsage`), so a report can tell when
a role didn't run only on its model.

Every session also gets `--max-turns`, from `max-turns <role> <turns>` lines in the same file (80 for `build` and
`fix`, 30 for the reviews when a role has no line), so an agent going in circles can't spend the account's usage
window. A session that stops at its limit fails the round with a note (`turn_limit`, "the builder hit the turn limit
of 80") and its spend is still recorded. The builder's next round is handed what the stopped session committed since
the round began and the `Left:` lines it wrote last (`mestari/turns.rs`; see `workflow.md`), and told about a merge it
left with conflicts, if there is one. A reviewer that hits the limit first runs once more in the same round, in a fresh
session told to stay focused, and the other reviewer's finished verdict is kept. If it hits the limit again, its worktree is put back as after any review, the round fails and
the builder is told to make the change easier to review. The same kind of step (build or review) failing a round on
its limit a second time in a run escalates with a question that says so, instead of using another round.

Agents run with `--output-format stream-json --verbose`; Mestari folds the stream back into its final `result` message,
with the latest `rate_limit_event`'s `rate_limit_info` added when the result has none of its own. That object has the
binding limit's `status` and `resetsAt` (`rateLimitType`) and each window's `utilization` and `resetsAt` under
`unifiedWindows`. A step records the usage window when that object is there: `window_status`, `window_used_percent` and
`window_resets_at` (the fullest window's share and reset, or while the status is a warning or rejected the binding
window's, until the binding limit resets), and `windows`, each named window's `used_percent` and `resets_at` (a
top-level `utilization` counts as one window named by `rateLimitType`). All are absent for a Claude Code that reports
nothing, and `paja run --check` warns when none of the latest five steps has them. Before a `build` or `fix` session,
and before a new item is claimed, Mestari reads the latest recorded state. It holds the step back when the status is
`rejected` (the limit is hit) and its reset is still ahead, or when a window that hasn't reset is used at least its
share: the session share (the `session-limit` setting, else `window <percent>` in `.paja/models`, default 90) for
`five_hour`, the weekly share (`weekly-limit`, else `window weekly <percent>`, default 95) for a `seven_day` window, and
for any other name the session share when it resets within about five hours of the step, else the weekly one. A step
recorded before `windows` was kept is judged on its one window the same way. With several windows over their share, the
hold lasts until the latest of them resets. A warning status alone holds nothing back: Claude Code warns well before a
weekly window is full. When a step is held, the round is recorded as `usage_limit` with `window_hold: true`,
`window_why` (which window, its share and the setting whose change releases it, repeated on each pause line until the
reset), `window_rejected: true` when the hold is on Claude Code's own `rejected` status, and a detail that names the
window and its share (as when Claude Code stops at the limit), so the item stays active with its worktree and `paja run`
resumes it after the reset, and stderr says when. A new item isn't claimed at all (no status event) and the pass reports
`paused`; an item to resume is let through. Reviews still start, so a built change isn't left unreviewed. An older Paja
held builds back on the first warning; its held rounds (no `window_hold`, a detail starting "the usage window is nearly
used up") pause nothing now, and the next build is judged again by the rule above. A hold with `window_hold` is not
judged again: it pauses every run (and the factory) until its reset even when `.paja/models` later raises the share, so
workers don't start only to hold again, unless the person changes the `session-limit` or `weekly-limit` setting after it,
which releases it (see [Settings](#settings)); a hold with `window_rejected` (or, from an older Paja, the `window_why`
"Claude Code's usage limit is reached") is never released. A window with no known name that resets within about five
hours of the step is judged on the session share even when it is a weekly window near its reset; such a hold lasts at
most those five hours.

A pass that finds a window used up to its share before it claims anything records nothing (no round), so a factory's worker
that ends `paused` can't be told apart from a free queue by the log alone. The factory therefore copies the pass's
`resets_at` and `why` onto that worker's `pool.worker` done event (`outcome: "paused"`), and starts no worker or planner while
the repository's latest finished worker is such a pause and its reset is ahead, just as for a recorded hold; an item left
active waits too, since its next build would be held by the same window. A change of the `session-limit` or
`weekly-limit` setting made after that worker started releases it (a changed `window` line in `.paja/models` doesn't, as
for a recorded hold), and so does a later worker of the repository that ended otherwise. `paja factory status` (and MCP's
`pool_status`) carries the pause as `paused: {until_ms, why}`, null while nothing holds the factory back, and its queued
items wait with "paused until a usage window resets at …"; Paja Desk shows the factory as paused and the line under its bar
says until when and why.

**Usage checks.** Paja learns how much of a window is used only from what a session reports, so a window reset early
would hold the factory until the reset recorded from an old reading. A paused factory therefore checks the window itself: once
the latest reading (a step that reported a window, or an earlier check, a failed one included) is 30 minutes old, it
runs one tiny headless Claude Code session (`claude -p` with no tools at all, one turn, `--model haiku`, auto mode, no
settings files or MCP servers, a throwaway `PAJA_HOME`) and reads the window from its `rate_limit_event`. It runs where
the agents run, in the sandbox when there is one (which has its own sign-in, and may be signed in to another account
than the host), else on the host in an empty scratch folder; it can't run a command or touch a file, so it needs no
hook. The check runs on a thread of its own, so the factory's ticks go on meanwhile, and a factory starts at most one a minute
whatever the log says. `paja factory check-usage` (MCP `pool_check_usage`, Desk's **Check usage now** on the pause line)
runs the same check by hand. Each is recorded as `usage.checked`: `{step, held, resets_at, why, rejected}`, judged by
the shares of the repository that ran it (the settings, else its `.paja/models` on the default branch's tip), or
`{error}` (with the step, when there was one). A check's step is the latest reading of the window that later runs judge
by; a failed check's is not. One with `held: false` releases every usage hold recorded before it (a held round, Claude
Code's own stop, a paused worker, an earlier held check), so the factory goes on at its next tick and a `paja run --every`
waiting for a reset wakes; another repository with a lower share then judges the same reading again and pauses again.
One with `held: true` pauses like a hold Mestari made (a changed limit releases it, Claude Code's own `rejected`
doesn't). A check Claude Code refused at its own limit (`rejected`, or a 429) without a reset time ahead is never `held:
false`: it is recorded as failed. A check that fails (no `claude`, signed out) releases nothing and waits its turn.

**Usage limit.** When any agent step (a fresh or resumed build, either reviewer) fails on the usage window
(`api_error_status` 429), nothing needs deciding: the window only has to reset. Mestari records the step's spend from
the failed result and the round with the verdict `usage_limit`, adding `resets_at` (milliseconds since the epoch) when
Claude Code says when the window resets (a `resets_at` field; else the `resetsAt` of a `rejected` window in the result's
`rate_limit_info`, which is where current Claude Code says it, since its text reads "You've hit your 5-hour limit ·
resets 3pm (UTC)"; else the epoch seconds after the `|` in an older Claude Code's "usage limit reached" text; a time
Claude Code gave that is already past counts as none). A real stream at the limit is kept as
`crates/paja/tests/fixtures/usage-limit-stream.jsonl`, so a change in that format fails a test. When Claude Code stopped
the step, the round also keeps its failed result as Paja read it (the stream folded into its final result,
`claude_result`) and Paja's error text (`claude_error`: Paja's prefix, then Claude Code's output or the result's text),
both bounded (strings clipped to their end, which holds an older Claude Code's reset time, so a long output loses Paja's
prefix first; `rate_limit_info`, which holds today's, is always kept, its numbers intact; lists cut to their last 20
items, and a result still over 32 KiB cut to its plain fields, `rate_limit_info` and its usage, then if need be to only
the fields reading a limit needs, still with `rate_limit_info` and its usage); a round from the "nearly used up" check
has both null. An `error` round from a failed or erroring `claude -p` step that printed a JSON result (not a turn-limit
stop) keeps `claude_result` too (without one, only `detail` has the text), so a limit in a new format Paja doesn't
recognise is in the log as well. The format of a real limit can then be read back and kept as a test fixture, once its
local paths and session id are replaced. Mestari keeps the environment, so the builder's uncommitted edits survive, and
leaves the item active: the run reports `usage_limit` and the next `paja run` resumes the item in the round that was cut
off, like after Ctrl-C. A limit hit by the arbiter, triage or the planner is not recorded this way. Before a recorded
`resets_at` (the window is the account's, so any item's counts) `paja run` claims and resumes nothing: it reports
`paused` with `resets_at` and `why` (the window that holds it, or Claude Code's own limit) and says on stderr when it
can run again, and `paja run --every` waits until then instead of polling the queue; `paja run --workers` likewise
starts no worker and no planner until then. When no reset time is known
the next run may try again, but a second stop in a row without one parks the item with a question to wait until the
window resets, so a broken sign-in or account can't loop. The parked item keeps its environment, so the builder's
uncommitted edits survive the question; nothing removes it when the issue is closed instead of answered, so `paja run
--check` warns of an environment whose item is closed and names the command that frees it. A 401 or 403 stays an error
that parks the item and asks the person to sign in again.

Before Vasara's checks in every round, Mestari fetches the default branch and merges it into the environment's branch
when the branch doesn't hold its tip yet, so the checks, the reviewers and CI judge the change as it would land, and a
branch built on an old default branch never reaches the pull request. The diffs reviewers read then start from that
tip. A merge that conflicts is left in progress and the round goes back to the builder, naming the conflicted files;
the builder resolves them and commits, which finishes the merge. A merge it leaves with conflicts stays in progress
and goes back to it, naming the files that still conflict and any review blockers.

On `land`, Mestari pushes the exact commit the checks and reviewers judged as the branch, then asks GitHub through
`forge::Forge` (`GhForge` below) to open a pull request, wait for CI with `gh pr checks --watch` and, once every listed
check passed, for every check that ran on the pull request's earlier commits or on the pull request last merged into
the default branch to finish on its head too (`Forge::check_history`, `forge/gh_forge/history.rs`;
[landing](landing.md)), and merge it, and marks
the item landed. The wait has a limit, 120 minutes unless
`.paja/ci` names a `wait <minutes>` and counting the wait for checks to appear, since the run holds the repository's
turn to land through it: CI still going at the limit lets the turn go and waits again from the back, and after the
third wait asks the person with the checks as `gh` last showed them; `stop now` ends the wait like any other step. A
red CI goes back to the builder as another round, like a failed check,
with the failing checks and the end of the first failed job's log (`gh run view --job <id> --log-failed`); the pull
request stays open and the next round pushes to it. So do checks that never start because the default branch moved on
meanwhile (GitHub runs none on a conflicting pull request), looked for every five minutes without checks and when the
wait ends: the next round merges it in, as a `conflict` round. Otherwise checks get up to 30 minutes to appear, since
GitHub is sometimes that
slow to start a workflow; none by then, or any other CI error (a `gh` or network failure), is waited for again like CI
still going, since another round can't fix it. The third such wait asks the person with Mestari's own brief, saying
the change needs nothing and recommending another wait; the arbiter is skipped. The merge is a squash when
the repository allows it, otherwise a rebase, otherwise a merge commit; a repository that allows none escalates with the
setting to change. When `gh pr merge` fails, Mestari asks `gh repo view` why rather than reading the error's wording: an
account below write access, or the chosen method now off (an answer is enough when another is still on), escalates
naming the fix. A refusal those settings don't explain, such as a token without write scope or a branch rule, is an
error the item is parked on with gh's message. Once answered, the next run lands through the pull request already open.
On `escalate`, five failed rounds or an error it can't fix, it comments on the issue with the question (redacted like a
follow-up: the factory home, repository and home folder named, tokens hidden, mentions made inert, code fences made
plain text so the frame after a quote never renders as code) and marks the item escalated; the branch keeps the work.
Agents run with a throwaway `PAJA_HOME`, so they never touch the factory's own state. Each step is recorded as
`run.started`, `run.step_started` (a builder session's id, before it runs), `run.round`, `run.landed` or
`run.escalated`, plus a `run.follow_up` (`error` `not filed: ...`, never an issue) for each review finding the change
landed without. Before an escalation Mestari's arbiter agent looks at it: `run.arbitrated` (`number`, `verdict` `answer`
or `escalate`, the `answer` or the `question`, `model`, `overruled`, `steps`) follows, and for an answer a
`work.answered` with `by: arbiter` and a status event that queues the item again, with no `run.escalated`. An
escalation's `work.status` carries the item's `brief` (see `landing.md`), which replays as the item's `brief` until its
next status change. `run.step` (`round`, `role`, `model`, `reviewer`, `pr`, and on a `checks` step in a sparse checkout
`outside_cone` with at most 20 of the changed files outside the cone and `outside_cone_more` counting the rest) records
that a step starts, so the run can be followed from outside its terminal: an agent step under its `.paja/models` role,
`checks` for Vasara's checks, and `ci` (or `land` with no CI) once the pull request `pr` is open; logs from before
`run.step` replay with no steps. `run.pushed` (`commit`) records each push of the item's branch to land it. A later
landing pushes over that branch only when origin has none, a commit the change builds on, or the latest `run.pushed`
commit; anything else is someone else's work, so Paja stops and says how to look at it. It asks origin, never the local
remote-tracking ref, which a merged pull request's deleted branch or any `git fetch` leaves wrong. Logs from before
`run.pushed` give no pushed commit, so only the other two cases push. `run.checked` (`round`, `commit`, `base`) records
that Vasara's checks passed on a commit. A round can be recorded twice in one run: a later `run.round` for the same
`round` is how that round ended, such as a round approved for landing that then fails at the turn to land (a conflict or
failed checks on the latest default branch, or failed CI) or errors. Readers take the later record: the `run` of `paja
work show` (and Paja Desk's run view) shows the round once, with the later verdict and detail in place of the earlier
ones and the steps of both. A `run.round` of a round after which the loop goes on carries `next`: the `feedback` for the
next build and the `prior` review (`reviewed` commit, `blockers`, `follow_ups`, clipped like `detail`) or null, and with
no `prior` the `noted` findings outside the change the latest review named, for the next review. A round whose review
approved or escalated has no `next` and carries them as `noted`, an empty list when there are none, which a resumed run
of that round takes over the earlier ones. A round every reviewer approved also carries `approved`: the `reviewed`
commit, the `commit` it lands as, how many `reviewers` approved it and all the `findings` it lands with, in the change
and outside it, so a resumed run lands it without reviewing again. A `run.checked` with `landing` true is of Paja's own
merge of the default branch into the approved change, which moves the approval's `commit` to it; checks on any other
commit in that round, or a later review in it that didn't approve, take the approval back. A round stopped or ended on
an error has no `noted`, and older events without these fields stay readable. Each `run.round` event also lists the
round's agent steps under `steps`: which step (`build`, or `review` with its `reviewer` number), the models used (Claude
Code's `modelUsage`), the input, output, cache-read and cache-creation tokens, the estimated `cost_usd`, `num_turns`,
`duration_ms` and `session_id` from the `claude -p` result. While a round runs, what its agents spent so far is
recorded apart, so a worker's figures grow before the round ends: every 30 seconds, when it changed, each `claude`
session of an item's step records a `usage.live` event (`repo`, `number`, `round`, `role`, `reviewer`, a `call` that
names the session, its input, output and cache tokens so far, `cost_usd` and `done`). The tokens are added up from the
`assistant` messages of the session's `stream-json` output, each model reply once at its latest figures; when the
session ends, one more event holds its result's own totals and, for a session that didn't resume another, its cost
(Claude Code says what a session cost only in its result, and a resumed one's result counts the earlier rounds too).
Only an item's run records these (an agent outside a step, such as a planner or a spec draft, records none, nor does
the arbiter, whose spend `run.arbitrated` keeps rather than a `run.round`), and
they aren't `run.` events, so they stay out of the activity Desk streams. `pool::status` counts, for each worker, the
latest event of each session recorded after the item's latest `run.round`; that round's own figures replace them once
it is recorded. A round that stops on an error still records the steps that
already ran, as a `run.round` with verdict `error` and the error as its detail, before the item is parked. A field the
result lacks is `null`, never zero, and rounds recorded before steps were kept have none. Replaying those events gives
each work item a `usage` total (null until a step is recorded) in `paja work` JSON and the matching MCP tools; a step
with missing fields counts in its `unknown_steps` and adds only the fields it has, so each sum is a lower bound; a
recorded step Jono can't read counts as unknown and adds nothing, so a bad usage record never stops the queue, and the
sequence number of its event is listed in `unreadable_events`. While it works, `paja run` prints one progress line per
step on stderr (the issue it picked, each build round, the checks, each review and its verdict, waiting for CI, landed
or asked, and with `--every` each wait), so stdout keeps its JSON. `paja run --every 5` keeps going, checking an empty
queue every five minutes.

### The run record

`paja work record <n>` (MCP `work_record`, the same JSON) tells how one item was built, rebuilt by
`mestari::record` from the event log alone: it starts no process and keeps no second store. The record holds:

- the spec: the issue's text as Jono last imported or changed it, and whether a `work.drafted` of its title shows `paja
  work draft` drafted it;
- the plan: the latest `pool.planned`, each `pool.admitted` and `pool.drift`, or "no plan" for an item that ran without
  a factory, with the planning agent's `account` when one was published;
- every run (`run.started`) with its rounds. A round lists its `run.step` roles and models, each step with the
  `problems` its `run.problem` events reported, its `run.checked` commits
  and checks passed, the files `run.changed` names and each `run.reviewed` verdict. From `run.round` it takes the
  verdict, the detail, the findings (`next.feedback`, `next.prior.blockers` and `follow_ups`, `noted`, `approved`) and
  each step's spend, from `run.account` each agent step's own account (`accounts: [{round, role, reviewer, text,
  cut, transcript}]`, in the order the steps ended), and from `run.transcript` whether each step's transcript was
  published (`transcripts: [{round, role, reviewer, published, path, commit, reason, link}]`);
- whether the next round settled a round's blockers: `settled` when the next round's review approved or no longer lists
  them, `open` when it lists one again, and `not recorded` when no round after it ran a review;
- the arbiter's `run.arbitrated` decisions, each with the arbiter's `account` when one was published;
- the escalations (`work.status` escalated, with `run.escalated`'s round), each with its brief, the person's
  `work.discussed` talk and `work.answered` answer;
- the discarded steps (`run.step_discarded`) and the failures: rounds ending `error` or `stopped`, and factory workers done
  with `error`;
- the reverts (`work.reopened` after `run.landed`) and the landing (the pull request, `run.pushed`, `run.landed`);
- what was spent, per role and model and in total, over the rounds, the arbiter and the talk. As in `usage.rs`, a step
  missing a token figure counts as not recorded and adds nothing; one with tokens but no cost adds no cost.

The same fields are rendered as `markdown`, which is what the command prints without `--json`. Nothing in the record
comes from the clock, so the same log always renders the same Markdown. A part an older log lacks, or holds in a shape
Paja can't read, is left out and doesn't fail the record. An unknown item fails as `paja work show` does, naming `paja
work sync`.

#### What a step publishes: `.paja/open`

`.paja/open`, read from the default branch's commit like `.paja/models` and never from the branch under review, says
how much of each agent session behind a change is published, and whether the run record is published on GitHub. It
holds `key = value` lines (whitespace around `=` allowed, blank lines and `#` comment lines ignored): `record = off`
turns publishing the record off (any other value, or no `record` line, leaves it on; see [Publishing the
record](#publishing-the-record-mestaripublish)), and one `sessions = <value>` line says:

- `summary`, the default (also with no file or no `sessions` line): each agent step's own final account goes in the run
  record;
- `full`: as `summary`, and each agent step of `paja run` (`build`, `fix` and each review) also publishes its redacted
  transcript to the `paja-records` branch (see [Transcripts](#transcripts-paja-records));
- `off`: no account is recorded, and the run record carries none.

An unknown key or `sessions` value, a line without `=` or a key named twice stops `paja run` before it claims anything, with
an error naming the file, the line and the accepted values; `paja run --check` reports the same as a failed Mestari
`open` check with the fix, and a readable file as ok with its mode. `paja factory plan` reads it before it starts a
planning agent.

When a step ends, Mestari records its account as `run.account` (`repo`, `number`, `round`, `role`, `reviewer`, `text`,
`cut`; logs from before transcripts were published also hold `transcript: "not published"` with `full`), under the home
lock like every write. Each role's account is:

- `plan` (round 0): the paths the planning agent chose and its own explanation (the `why` its schema asks for, else its
  closing text). Recorded with `pool.planned`, under the same lock, and only when the agent ran: a plan taken from a
  `Touches:` line records none;
- `build` or `fix`: the session's closing result text under `## Result`, and its question under `## Question` when it
  asked one;
- `review`, `re-review` or `review-2`: the whole review it returned (verdict, summary, comments, the question of an
  `escalate`, every finding), with `reviewer` 1 or 2 as in `run.reviewed`;
- `arbiter`: its verdict, its reasoning, and its answer or the question the person is asked (with why Mestari overruled
  an answer), recorded just before its `run.arbitrated`; without a usable verdict, what it said.

Every `text` is redacted as a public comment is (see `landing.md`), with the checkout the agent ran in named
`<repository>`, then cut at 20,000 characters with `cut` true. Logs from before `run.account` replay with no accounts.

#### Publishing the record: `mestari::publish`

Mestari publishes each item's run record as one comment, which it keeps up to date, so the pull request and issue
threads stay short:

- **On the pull request**, once one exists. The record is posted right after `land::land` creates or reuses the pull
  request, and edited again at each later round that pushes to it, at escalation, and after landing, so the last edit
  shows the landed outcome. The body Paja writes links to the comment by its URL; a new pull request's body is edited
  once, after the comment exists.
- **On the issue**, when the item escalates or is parked before any pull request exists for it (`land::escalate`,
  which the arbiter's and the usage limit's parking go through, and a run that stops on an error). Once the log names a
  pull request for the item, later updates go there, and the issue's comment stays as it last was.

What is published is the record's Markdown (`paja work record`'s `published`, which is cut the same way, so only `paja --json work record`'s `markdown` has the whole record): the head, each round and the tail are
each redacted whole with `redact_for_comment` (factory home, checkout and home paths named, tokens redacted, mentions
and code fences made inert), and then cut so the comment, marker included, fits GitHub's 65,536-character limit. The
oldest rounds go first; a line where they were says which (``Rounds 1–2 were cut to fit GitHub's comment limit; `paja --json work record <n>` has the whole record in `markdown`.``), and a run whose rounds are all cut loses its heading too. When the newest
round alone is too long, only its last part is kept, from a line's start, and the line says so. A record too long even
without rounds keeps its start and says it was cut.

Each comment starts with a hidden marker naming the item, `<!-- paja-run-record #<n> -->`, added after redaction
(which breaks `<!--`). To find the comment again Mestari lists the issue's or pull request's comments and takes the one
that starts with the marker and whose author is the account `gh` is signed in as (`gh api user`, asked once per
process), so a pasted marker can't make Paja edit someone else's comment. It edits that one with `gh api -X PATCH
repos/{owner}/{repo}/issues/comments/<id>`, or posts a new one; the body goes in a file (`-F body=@<file>`), never on
the command line. A private repository is published to the same way.

A post or edit is recorded as `record.posted` (`repo`, `number`, `target` `pr` or `issue`, `url` of the comment). A
failed `gh` call (the lookup, the post, the edit or the pull request body's link) is recorded as `record.failed`
(`repo`, `number`, `target`, the redacted `error`) and said on stderr, and never stops a round, an escalation or a
landing. `record = off` in `.paja/open` on the default branch, read through `ahjo::show_on_default_branch`, turns
publishing off: nothing is posted, edited or linked. Paja Desk's item view shows the same published text read-only,
whatever `.paja/open` says.

#### Transcripts: `paja-records`

With `sessions = full`, `records.rs` publishes what each agent step of `paja run` did: the builder's, each reviewer's and
the arbiter's. The agents' own stdout is
stream-json; `agent::claude_with` folds it into the one result every caller reads, as always, and only while a run
publishes transcripts does it also keep the raw lines for the step (`keep_streams`, `take_streams`), every session the step ran
(a failed resume and the fresh session after it, say) with the throwaway `PAJA_HOME` each ran with. A step of more than one
session shows each under its own heading, and its header says how many. Nothing Mestari decides comes from the kept stream.

When a build, fix, review or arbiter step ends (whether it succeeded or not), its stream is rendered as Markdown: a header
(issue, round, role, reviewer, model), the assistant's text messages in order, each tool call (its name and input) with
its result under it, matched by `tool_use_id`, and the final `result` text (a reviewer's `structured_output` too).
System and init messages and `rate_limit_event`s are left out. The renderer only reads the stream.

Redaction fails closed. Before the text is written anywhere:

- the factory home (`<paja-home>`), the repository (`<repo>`), the worktree (`<worktree>`), the agent's throwaway home
  (`<agent-home>`), their spellings in the sandbox when one ran the step (and the sandbox's own scratch home), and the
  user's home (`<home>`) are named instead of shown, with either separator, with Windows paths in any letter case and
  with doubled separators as JSON escapes them;
- credential shapes become `<redacted>`: the token prefixes and leads public comments redact (`ghp_`, `gho_`, `ghs_`,
  `github_pat_`, `sk-`, `Bearer …`, JWTs and the rest), whole private-key blocks, and `user:password@` in URLs;
- every value of Paja's environment (which the agent's comes from) and of the git identity passed to the agent that is
  at least 8 characters long becomes `<env:NAME>`;
- a tool call Paja's deny-list hook blocked (its result carries `Blocked by Paja's deny-list`, which `paja hook` prints)
  shows only a line saying so: neither its input nor its result.

The text is then scanned again with the same credential patterns. A match, a stream Paja can't parse (or one that
printed nothing), or a path it can't tell (no home directory, a sandbox path it can't spell) means the transcript is not
published, with that reason; never a part of it. Each tool result is cut to 8 KiB first and the whole transcript to
256 KiB, each at a line's end, with a line saying how many bytes were left out.

The transcript is committed as `records/<issue>/<round>-<role>.md` (with `-<n>` for reviewer *n* when the round has two)
to the orphan branch `paja-records` in the item's own repository. The commit is built with git plumbing in the
repository the environment comes from: `hash-object`, then `read-tree`, `update-index`, `write-tree` on a temporary index
of its own and `commit-tree --no-gpg-sign` as Paja (so a repository's `commit.gpgSign` never stops it), never checked out, so the item's worktree, its branch and the default branch are
never touched. Its parent is the branch's tip on origin as `ls-remote` reads it (its objects fetched without writing a
ref or `FETCH_HEAD`); with no branch yet it has none, which makes the branch orphan. It is pushed as landing pushes,
with `--force-with-lease=refs/heads/paja-records:<tip seen>` (empty when there was none), so a commit only ever goes on
top of the tip Paja saw. When the push is refused because the tip moved (another worker published), the commit is built
again on the new tip, up to three more times. Paja never deletes or rewrites the branch and pushes no other ref from
here. The git runs in the repository's own checkout rather than the environment's worktree: both share one git directory,
so it is the same configuration and the same access landing uses, and the objects it fetches and writes there are only
added, which other workers' git never conflicts with.

The tamper lock holds here too. A session whose git guard found changed configuration leaves no stream behind, and a step
whose result is a tamper error (or whose repository is already locked) runs no git at all for its transcript, not even to
read origin's address: it records `published: false` with a fixed reason, and the tamper stop takes over. If the cut
for the size cap lands inside a code fence, the fence is closed before the line that says what was left out.

After each such step Mestari records `run.transcript`: `repo`, `number`, `round`, `role`, `reviewer` and `published`,
plus `path` and `commit` when it was published, or `reason` when not (redacted as a public comment is, with origin's
address named `<origin>`). Publishing never fails the run: every failure is `published: false`, and a progress line
on stderr says so. The run record keeps them as each round's `transcripts`, and each account's `transcript` links its
file at that commit (`<repository>/blob/<commit>/<path>`, when the issue's URL names the repository; else the path,
commit and branch) or says `not published (<reason>)`; a step with no account gets a line of its own. `paja work show`
shows the same on each of the run's steps (`transcript: {published, path, commit, reason}`).

### Posti

The comment on the issue is posted with the person's own token, so GitHub doesn't notify them about it. Posti
(`posti.rs`) tells them instead, next to that comment: when an item escalates (or is parked on an error, or is set
`escalated` by hand with `paja work set` or the `work_set` tool), when a pass of `paja run` fails (with or without
`--every`; of failed passes in a row, only the first; not for a mistake in how a single `paja run` was started, such as
a `--repo` that isn't a directory or an `--item` that isn't queued, which is in front of the person already), when a
run stops for a person, when a change lands with review findings still open at the round limit, which no issue holds,
and once per repository for each `.paja/models` role this Paja skips. Each notice names the repository and, for an
item, the issue, its title and the answer command. An escalated item's issue also gets the `needs-answer` label
(created when the repository lacks it), which `paja work answer` removes, so the person can filter or subscribe to it
on GitHub. An item set `escalated` by hand gets its own notice: it says so and points to `paja work show`, since its
note stays on this machine. Setting an item that is already escalated to `escalated` again sends no second notice and
only tries the label again. The notice goes first, so a slow `gh` doesn't hold it up; a label that can't be set is
reported on stderr and the run carries on. `paja work list` shows escalated items first, each with its answer command.
A notice goes to two channels:

- **Local.** `PAJA_NOTIFIER` names a program, run with the title and the text as its two arguments; `desktop` asks for
  a desktop notification (a Windows toast through Windows PowerShell, `osascript` on macOS, `notify-send` elsewhere,
  through `platform.rs`); `none` turns it off. Unset, the `notifications` setting decides: `desktop` always, `off`
  never, and `auto` (the default) only when stderr is a terminal, so scripts and tests never show one.
- **Push.** `PAJA_NOTIFY`, else the `push-url` setting, else the first line of `.paja/notify` on the default branch that
  isn't empty or a `#` comment, names an `https://` URL, such as an ntfy topic. Plain `http://` is only for this machine
  (`localhost`, `127.x.x.x` or `[::1]`), since a notice crosses the network, and then goes past any configured proxy.
  Paja POSTs the title and text there with `curl`. The texts hold no question, error or local path, since a push leaves
  the machine; the question stays on the issue and the error in the terminal. The issue's title is included, so pick a
  private topic for a private repository. A repository the tamper lock holds isn't read for the URL.

Unlike the settings `paja run` reads from the default branch's tip as fetched, `.paja/notify`, `.paja/labels` and
`.paja/queue` are read from local refs, which an agent with local git in a worktree could move. That could send the
notice's text to a URL it picks, or change the work and follow-up labels and whether Jono takes follow-ups, for the
passes that read them. The default branch is the one `gh repo view` names, read as `origin/<name>` and nothing else
(when it isn't fetched, Paja says to run `git fetch origin <name>`), since code in a worktree can point `origin/HEAD` at
the pushed review branch or make a local `main`. When `gh` can't say (it fails, takes over 15 seconds, or names no
usable branch) it is `origin/HEAD`, else `origin/main`, else `main`, and an `origin/HEAD` that isn't a symbolic ref, or
points outside `refs/remotes/origin/` or at one of Paja's own `paja/` branches, is refused with the fix,
`git remote set-head origin -a`. A name from `gh` is reused for five minutes per repository, so a `work sync` asks once,
and its failure to say for 30 seconds. `paja run --check` finds the branch the same way, and warns when it skipped an
`origin/HEAD` it wouldn't trust.

Each attempt appends `notify.sent` or `notify.failed` (`repo`, `number`, `kind`: `escalated`, `left_findings`,
`pass_failed`, `stopped` or `skipped_role`, `channel`, the `error`, and for `skipped_role` the roles it named as
`subject`), so Paja Desk can show the same inbox. A notice that can't be delivered never stops the run: it says so on
stderr once per channel, and every notifier is stopped after 15 seconds. The other waits are 15 seconds too: the
repository name Jono asks `gh` for (the notice goes without it after that), the default branch's name Posti asks `gh`
for when it reads `.paja/notify`, and the home lock its record waits for (the record is skipped after that), and a `gh`
stopped while it runs takes what it started with it. With every channel on, one notice holds up the run for about a
minute and three quarters at most, and a skipped-role notice up to 15 seconds more for Posti's lock; only the local git
calls that read `.paja/notify` from the default branch have no limit of their own.

## The deny-list hook

The hook is Portti, in Leima (`crates/leima/src/hook.rs` and `hook/`); `paja hook` runs it, and so does `leima hook`.

Every agent Mestari starts runs with `--setting-sources ""`, `--strict-mcp-config`, `--tools` naming only the built-in
tools its role uses (`Read,Edit,Write,Glob,Grep,Bash` for builders, `Read,Glob,Grep,Bash` for reviewers, so no subagent
or web tool is defined at all), `--exclude-dynamic-system-prompt-sections` (the worktree's path and git status go in the
first message, so sessions in different environments share a cached prompt prefix) and settings that send each tool call
to `paja hook --root <environment> --home <factory home> --programs <list>` as a Claude Code `PreToolUse` hook. No
settings file and no MCP server is loaded, so neither the owner's settings nor a file on the branch can loosen the hook
or switch it off. Checked on Linux and on Windows (Claude Code 2.1.332): with these flags an agent lists exactly its
role's tools, `Glob` and `Grep` included. `--strict-mcp-config` is what keeps the owner's claude.ai connectors out too;
without it they would be listed beside `--tools`'s list, and the hook would still block every call to them. Because that
also skips `CLAUDE.md`, Mestari passes the default branch's `CLAUDE.md` with `--append-system-prompt`, so the branch
under review can't rewrite the rules its builder and reviewers follow. One too long for the command line (Paja keeps the
whole line, with the sandbox's wrapping, under 30,000 characters, as Windows refuses one over 32,767) goes with
`--append-system-prompt-file` (a print-mode flag, which every agent's `-p` session is) instead, so it is still system
prompt: a file Paja creates new for each session in the worktree's git directory, which the sandbox mounts too and the
change never holds, and removes when the session ends. Code in the sandbox, or a program an agent ran on the host, could
write there, so a file that differs from what Paja wrote when the session ends makes its work untrusted, a reviewer's
verdict included: it is discarded as when the hook never ran. The `paja init` agent is the exception: the repository it
sets up isn't one Paja works in yet, so its `CLAUDE.md` is data the agent reads and judges, never system-prompt
instructions. The bounds are passed in rather than read from the tool call, because the reported `cwd` moves when the
agent runs `cd`.

The hook adds to Claude Code's auto mode (always on, see Permissions below); it never replaces it. Auto mode is the
base layer, and its safety improvements reach agents through Claude Code updates. The hook is a thin layer for what only
Paja knows: no `git push`, the programs in `.paja/commands`, and fail closed. A rule goes into the deny-list only when it
is Paja-specific and auto mode can't know it; broad safety rules belong to Claude Code. For untrusted writers of the
repository's issues or code, and for long unattended runs (`paja run --every`, with or without workers), the sandbox below is
recommended; Paja uses it whenever `sbx` is installed.

- **Tools** are allowed by name: the file tools, Bash, and harmless ones such as `TodoWrite`. Any other tool, MCP
  tools included, is blocked. Subagents run in the same worktree in the foreground, under the same hook; one with
  `isolation` or `run_in_background` is blocked, since Claude Code would make its worktree without a call to judge.
- **Shell commands** must have one plain shape, because a shell has too many ways to hide a command: an optional `cd` to
  the worktree's root as a step of its own (an absolute path with no `.` or `..` parts, since bash's `cd` drops `..` as
  text before following links, and no leading `//`, which can name a network path; a symlink or junction that is itself
  the root is accepted, since cargo and git act on where they physically run, which trusts the link not to change
  between the hook's check and the shell following it), then local `git`, `pwd` and the programs the project lists
  (see below) joined by `&&`,
  each optionally piped into `head`, `tail`, `grep` or `wc` with no file arguments. No `$`, backticks, globs, a leading
  `~` or `=`, a `~` right after an unquoted `=` or `:` in any word (bash expands it in assignment-like words, even in a
  commit message; the hook refuses it in every word), redirections other than `2>&1`, or other separators outside single
  quotes. Only `RUST_BACKTRACE` and `RUST_LOG` may be set in front of a command, and only the value may be quoted
  (`RUST_LOG='debug'`): bash runs a word with a quote before its `=` as a program, so the hook refuses it and says to
  quote only the value. A value with a `~` is refused, since bash expands it after the `=` or a `:`.
- **Listed programs.** `.paja/commands`, read from the default branch like `.paja/checks` and never from the branch
  under review, names the programs agents may run besides local `git`: one per line, `#` comments allowed (`npm`,
  `node`, `pytest`, `go`). A line `review <program>` lets reviewers run it too; the other lines are for the builder
  (build and fix roles) only. A missing file lists `cargo` for every role, so a repository without one behaves as
  before. Mestari reads the file and passes the role's list as `--programs` (comma-terminated, `,` for none); a file it
  can't read or parse stops the agent, and a hook started without the list blocks every call. A listed program runs
  under the shape rules above and the generic checks: it must start in the worktree, and any word that names a path
  (also after `--flag=` or glued to a short flag, as in `-o./out`) must stay inside it and obey the write rules; a
  short-flag cluster with a path inside it (`-xvf/tmp/a`, `-xC..`, `-x.C/tmp/a`: a glued `.` starts a path only as `.`,
  `..`, `./` or `../` (or with `\`)), a letter before a `:` (a drive, as in `-xfC:x`; `-p8080:80` is fine,
  `-plocalhost:80` needs a space) or a `~` glued to the flag is refused, with the fix of putting a space before the
  value, and each dot name inside a cluster (`.git` in `-xf.git`) is checked like a path, as is what follows any `=`
  (`out=/tmp/x`, `out=clippy.toml`). Protected names compare in Unicode's upper case, as NTFS folds them
  (`ruſtfmt.toml`), without trailing dots and spaces or a `:` stream (`clippy.toml.`, `clippy.toml::$DATA`). Windows 8.3
  short names of protected names count too, also the hashed form NTFS falls back to (`GI3F2A~1`, `GI3F2~10`: two
  letters, then hex digits, eight characters with the counter). A program not on the list is refused with a message
  naming `.paja/commands` on the default branch as the fix. Only `cargo` and `git` have per-subcommand flag lists.
  Listing a program trusts it: the path checks look only at words that name a path (a slash, a leading `.` or a drive
  letter), so an interpreter such as `python` or `node` can run any code with `-c` or `-e`, and a build tool runs
  whatever the project's scripts say. List a program only when the project accepts that for the roles that get it, and
  use `review` lines sparingly.
- **Cargo and git flags** come from a list per subcommand, and anything not on it is blocked, so no spelling of an
  option can load other configuration, run a program or reach another file. Cargo runs build, check, test, fmt,
  clippy, run and doc, with plain names for packages, targets, test filters and lints. Git's subcommand comes first
  (so no `-C` or `-c`) and is one of add, commit, status, diff, show, log and rm; not `stash`, whose refs every
  checkout shares. Its revisions and paths must stay inside the worktree. `cargo fmt` takes options only with
  `--check`, since `--all` and `-p` can reach path dependencies outside the worktree.
- **Writes** stay in the environment: file edits and git's paths must resolve inside the root, with symlinks followed,
  and never reach a protected name at any depth, in any letter case, Unicode's included, and on every platform also
  as Windows would open them: with trailing dots or spaces, a `:` stream, or an 8.3 short name (reading them is fine).
  Protected names come in two tiers (`hook/protected.rs`). Built in, and not removable by any file: `.git`, `.github`,
  `.claude` and `.gitattributes`. The project's: `.paja/protected`, read from the default branch with the rest of
  Kaava and never from the branch under review, one file or directory name per line, `#` comments allowed, naming the
  files that only configure a linter, formatter, type checker or test runner. Mestari passes that list to every
  agent's hook as `--protected` (comma-terminated like `--programs`); a hook given none uses the Rust names (`.cargo`,
  `rust-toolchain`, `rust-toolchain.toml`, `rustfmt.toml`, `.rustfmt.toml`, `clippy.toml`, `.clippy.toml`), and so
  does a repository without the file, as before it existed. A file that can't be parsed stops the agent. The refusal
  names the file and says the rule comes from `.paja/protected` on the default branch. The hook's self-test tries a
  write to the list's first name and must see it blocked. `paja init` writes the file from each stack's names in
  `init/table.rs` (the stack's standard configuration names, and the others it knows that the repository has) and from
  the init agent's proposals, kept only when a file of that name is on the default branch; it lists every name in
  `.paja/high-risk` too, and `paja run --check` warns about a name `.paja/high-risk` doesn't cover. A file that also
  carries what a builder must edit (a package manifest) is high risk only. A file tool path may not hold `..`. `git rm` takes plain files only, and `git commit` needs `-m`. These rules cover
  paths an agent names; a file its code writes can still be staged by `git add -A`, and then makes the change high risk.
- **Reads** of single files outside the worktree are limited to `/usr` and dependency sources (`$CARGO_HOME/registry`,
  `$CARGO_HOME/git` and `$RUSTUP_HOME`, from the hook's own environment); never `/proc`, `/sys`, `/dev`, other hidden
  directories or the factory home. Searches (`Glob`, `Grep`, `LS`) recurse, so they stay inside the worktree, symlinks
  followed, and are blocked while the worktree holds a symlink out of the worktree. To keep that scan fast, a `Grep`
  without a `glob` leaves out the worktree's top-level `target` directory, which ripgrep never enters either, when the
  worktree's `.gitignore` names it in a line git and ripgrep read the same way (`target`, `target/`, `/target`,
  `/target/`). Git and ripgrep match ignore patterns with different engines, so no other directory is left out, and git
  is not asked. `target` itself is still checked for being a link out. Nothing is left out when any of these could make
  ripgrep search it after all: a `!` line in that `.gitignore` or in one above the worktree, a ripgrep ignore file
  (`.ignore`, `.rgignore`) in the worktree's top directory or above it, `RIPGREP_CONFIG_PATH`, a worktree without
  `.git`, a `.gitignore` that isn't a plain file or isn't all UTF-8 (ripgrep stops reading at the first bad line) or
  that is over 4 KiB or holds anything but comments, names and `*`/`?` (ripgrep drops a file it can't compile), a search
  that starts inside `target`, or a symlink into it. `Glob`, `LS` and a `Grep` with a `glob` always walk the whole
  worktree. These conditions follow how ripgrep reads ignore files, so a ripgrep change means checking them again. They
  also assume that Claude Code's `Grep` runs ripgrep with its default ignore handling (no `--no-ignore`, `-u` or
  `--ignore-file`) and in the hook's environment, which is where `RIPGREP_CONFIG_PATH` is read. The eval
  `evals/grep-ignores.py` pins both with real Claude Code; run it again after a Claude Code update. A file tool path may
  not start with `~`, a search pattern may not hold `..` or a path inside braces, and no tool may name a credential path
  (`.ssh`, `.config/gh` and the like).
- **Network tools** (`WebFetch`, `WebSearch`) are blocked.
- **On Windows** the same rules apply to Windows spellings, and paths the file system reads differently from how they
  look are refused rather than interpreted: device and UNC paths (`\\?\`, `\\server\share`), drive-relative
  (`C:foo`) and drive-less rooted paths (`\x`), names ending in a dot or space (`.git.` is `.git`), alternate data
  streams (`a:stream`), reserved device names (`NUL`, `COM1`) and characters Windows forbids in names. Names and
  credential paths compare without case and with `\` as a separator. A `cd` may name the root as `C:\...` or in Git
  Bash's `/c/...` form. Search patterns use `/` and stay relative. Junctions count as symlinks. Reads outside the
  worktree are limited to dependency sources (there is no `/usr`). Paja's scratch and stamp directories are created
  with a protected, owner-only ACL in one step (no window where the parent's applies), and the factory's hook
  directory is created that way or, if it exists, checked before every run to be owned by this user and closed to
  everyone else. Keep `PAJA_HOME` under the user profile (the default), so nobody else can rename the hook directory
  away. `paja run --check` (and Paja Desk's Start, which runs it) checks the home itself less strictly: owned by this
  user and open to no account but this user, SYSTEM, Administrators and CREATOR OWNER (which stands for whoever creates
  something in it), set on it or inherited, as a folder in the profile is. SYSTEM and Administrators can take any
  folder anyway. Hook command lines are quoted so `cmd.exe`, which Claude Code uses for hooks on Windows, and Git Bash
  read them the same way. Agent prompts reach `claude` on stdin, because a review prompt holds the diff and Windows
  refuses a command line over 32,767 characters.

It fails closed: unreadable input, missing bounds, a crash and running past its own 20-second deadline all block, and
the hook command ends in `|| exit 2` so a binary that can't start or is killed blocks too. Claude Code's own hook
timeout is set well above that deadline. The hook runs from a copy of the paja binary in the factory home, so an agent's
`cargo build` can't replace the binary that judges it; Mestari uses the copy only while it matches the running binary
byte for byte, and writes it again otherwise. Managed settings still load, so Mestari refuses to start agents when they
set `disableAllHooks` or `allowManagedHooksOnly`. Policy can arrive in other ways too, so the hook also touches a stamp
file on every call: an agent run that took more than one turn or changed the worktree without one is rejected, and its
branch is reset to where the run started. Only the two managed-settings locations (each file and its
`managed-settings.d` drop-ins) are checked up front. The stamp catches a hook that was silently dropped, not an agent
that forges it while hooks are off; containing that is the sandbox's job. Before each agent Mestari checks that the hook
blocks a `git push` (for a reviewer, a local `git commit`) with the deny-list's message and allows `git status`, and
refuses to start the agent if not. The hook is a guardrail, not a sandbox: code the agent writes still runs under `cargo
test`. Mestari takes away the easy ways that code could reach GitHub: agents run without GitHub or registry tokens, the
SSH agent or askpass programs, with gh's login, git's global and system configuration and every credential helper
switched off, and with the owner's commit name, email and global ignore file passed in instead. Vasara's checks run the
same branch code, so they run with the same environment. Agents and checks keep the owner's `HOME`, which Claude Code
needs to sign in and toolchain managers use to find cargo, so code they run can still read credential files there (such
as `.netrc` or cargo's `credentials.toml`), and a token written into the remote's URL is not covered: closing those is
the sandbox's job. That code could also change the git configuration, hooks or attributes the worktree shares with the
repository, to make Mestari's own git run a program with Mestari's credentials. So Paja's own git never runs hooks or a
file-system monitor, no git Paja starts honours replacement refs or grafts (and git's deprecation hint about grafts is
silenced, so it doesn't bury a check's output), and Mestari snapshots those files, and the owner's global git
configuration, before each agent and check run. Those files include every file git reads configuration from and the
worktree's links to the repository. If they changed, it parks the item, records `run.tampered` and stops with an error
naming the changed files, and for a configuration file the entries added, removed or changed with their old and new
values (a value shows only for settings known to hold plain flags and numbers, such as `core.bare` or `extensions.*`,
never for a command line, a path or anything that looks like a URL with a user or a header, and with a backtick shown as
`'`; a subsection shows only in `extensions`, `gc`, `index` and `feature`, so `remote.(hidden).url` and
`includeIf.(hidden).path` keep a URL, a local path or a token out; past 20 entries the rest are counted as "and N
more"), so a person can tell what wrote them (a `--every` loop included), without running git or gh there again, not
even to clean up or comment on the issue. The guard also notices another environment's links and configuration changing;
an environment another run (a factory's other worker) is adding while the snapshot is taken, whose `gitdir` and `commondir`
aren't both written yet, is left to the next snapshot, and one removed meanwhile doesn't count. Until a person has
checked that repository (found by its shared git directory, however its path is spelled) and runs `paja tamper-checked`
(MCP `tamper_checked`; `paja run --tamper-checked` does the same and goes on to run), every command and MCP tool that
runs git or gh there refuses: later runs, `work sync`, `work answer`, `work file`, `env create` and `env remove`. The
check lives in Ahjo: `ahjo::untampered` returns a proof (`Untampered`) that Ahjo's git helper and the gh helper in `forge/`
require, so a new command there can't run either without the check; in debug builds (the tests) Ahjo's helper also
panics when the directory it is given is in another repository than the proof's, so one proof can't stand in for another
repository. The proof is a check at one moment, not a lease: `work sync` and `work answer` check outside the home lock
and run gh afterwards, so a stop recorded meanwhile by another process is seen by their next call, not this one. Ahjo
checks under the home lock with the events it read under it, since a stop recorded meanwhile must be seen. Mestari runs
git, and the gh that has not moved behind `Forge`, through its own helpers after `ahjo::ensure_untampered`; landing, the
repository's settings and the escalation comments make a `GhForge` from `ahjo::untampered`'s proof. It keeps them (Ahjo's `git_command` and
`gh::program` are crate-private, so nothing outside the core reaches git or gh around the proof): between its steps the
guard below snapshots and compares the very files a tamper changes, which is the stronger, continuous check, and a
tamper it finds stops the run before Mestari's next git call. Configuration files are compared by the entries git reads,
leaving out `branch.*`, which ordinary git work writes; every other file byte for byte. The hook's copy is checked again
after each agent run, and a copy that changed counts as a run the hook never saw. Each phase takes its own snapshot, so
a change made between phases (by a process the code left running, say) is not caught. The files git reads configuration
from, and the includes they name, are listed from the worktree, where Mestari's git runs, and from the main checkout,
where gh runs git, since a conditional include (`includeIf.onbranch:`, `gitdir:`) can be active in only one of them, and
so are the owner's `core.hooksPath` and `core.attributesFile`, which such an include can set; each include is watched
against the directory of the file that names it, as git reads it, and so are the includes inside an included file, ten
deep as git follows them, whether or not their condition holds now, since a branch checked out later can make it hold.
An include, `core.hooksPath` or `core.attributesFile` entry git can't expand (`~nosuchuser/x`) stops the run rather than
going unwatched, as git itself would refuse it, and so does a repository whose path has a line break. An attributes
file (`core.attributesFile`) that is a configuration file the guard watches is refused, since ordinary git work writes
`branch.*` entries there. A file reached by two spellings is watched under both, since a symlink between them could be
swapped for a file later. The guardrail's limit stays: code that runs as the owner can still change things none of these
checks look at, and only the sandbox closes that. Reviewers run the hook with `--read-only`: no file edits, no `cargo
fmt` without `--check` and no git command that changes the branch; after the review, the branch and worktree are put
back where it started, whatever the code its builds ran did. Because no settings file loads, agents authenticate the way
`claude` does without one (a signed-in subscription or `ANTHROPIC_API_KEY`), not through `apiKeyHelper` or provider
settings.

The limits above (credential files in `HOME`, the shared git configuration, the hook's copy, the stamp) are what the
sandbox below closes when it is on.

### Settings

The person's own choices for this machine are Paja's settings (`settings.rs`), so setting Paja up is filling in Paja
Desk's **Settings** or running `paja settings set <key> <value>` (`paja settings reset <key>` for the default; MCP
tools `settings` and `settings_set`), not editing files or variables. Each change is a `settings.set` event,
`{key, value}`, with a null value for back to the default; the latest one for a key decides, and a value that no
longer fits its setting (written by another Paja) or a key this Paja doesn't know counts as unset, so the log stays the
only store. Every value is checked before it is recorded. The settings are the home's, for every repository it runs,
and agents run with a throwaway home, so they can't change them.

| Key | Takes | Default | What it does |
| --- | --- | --- | --- |
| `session-limit` | 1 to 100 (percent) | 90 | The session (five-hour) window's share from which Mestari starts no build or claim. Set, it wins over `window` in `.paja/models` |
| `weekly-limit` | 1 to 100 (percent) | 95 | The same for a weekly (seven-day) window. Set, it wins over `window weekly` |
| `check-every` | 1 to 1440 (minutes) | 5 | How often a run Desk keeps going (**Keep running**, **Start**) checks an empty queue: Desk passes it as `--every` |
| `notifications` | `auto`, `desktop`, `off` | `auto` | Posti's local channel when `PAJA_NOTIFIER` is unset |
| `push-url` | an `https://` URL (`http://` only for this machine) | none | Posti's push channel when `PAJA_NOTIFY` is unset; it wins over `.paja/notify` |
| `unattended-host` | `refuse`, `allow` | `refuse` | Whether a run nobody confirms may start on the host (see The sandbox) |

The limits are read again before each build, so a running `paja run` uses a change from its next build, and a change of
either releases a usage-window hold recorded before it (`usage_pause_why` skips a `window_hold` round older than the
latest `session-limit` or `weekly-limit` event, and a `paja run --every` waiting for the reset checks again within two
seconds); Claude Code's own `rejected` stop still holds until its reset. The notification settings are read for each
notice. The push URL is kept in the log, which `paja log` prints, so one with a name or password in it is refused. What
a repository decides for itself (its checks, high-risk paths, models and turn caps) stays in its `.paja` files, read
from the default branch, out of reach of the change under review.

One choice is a repository's rather than the machine's: the model an agent role runs on there. The person picks it in
Desk's Settings, under **Models for** the repository chosen in Desk (a dropdown per role: the file's model, then
`suggested`, Paja's list of models; and one of `efforts`), or with `paja settings model <role> <model>
[--effort <effort>]` (`--reset` to hand the role back to the file; `paja settings models` lists them; MCP tools
`models` and `models_set`). Each choice is a `settings.model` event, `{repo, role, model, effort}`, keyed by the
repository's `owner/name`, with a null model for back to the file. A role with a choice runs on it instead of its line
in `.paja/models`; the file's other lines (`fallback`, `max-turns`, `window`) still apply. Every role but `init`, which
runs before Paja knows the repository by name, can be chosen, and the model must be a plain name (letters, digits, `.`,
`-`, `_`, `[`, `]`) and the effort a known one, as in the file. The choices live in the home's log, which agents can't
reach, so like the file they are out of reach of the change under review. `paja run`, the factory's planner, `paja
triage`, `paja work discuss` and `paja work draft` read them with the file (`mestari::models_on`), and Kaava's roles
say where each model comes from (`set_in`: `models` or `settings`, and the file's `file_model`). This lets a repository
run on a stronger model while its design is young, say Fable for build and review, and come back to the file's lineup
later without a pull request.

### The sandbox

The sandbox is a [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) (`sbx`) backend, on by default whenever
one is available: `paja run` (and the factory's workers, `paja triage`, `paja factory plan` and `paja init`'s agents) runs
every agent session and every check command of Vasara inside a long-lived sandbox of the repository's own,
`paja-<folder>-<hash of its git directory>`, which every run of that repository reuses: a sandbox's mounts are fixed
when it is made, so one shared by every repository could reach only the first one's git data. A sandbox named `paja`
(one per machine, before this) is still used while `sbx ls --json` shows it mounts every directory the run needs
(when the listing fails, Paja asks the sandbox itself), and a scratch repository under the environments (the one
where `paja init --new` asks which programs a generated skeleton needs) uses it too, so none leaves a sandbox behind; `PAJA_SBX_NAME` names one outright. A run reuses its sandbox only when the directories it needs are mounted in it;
otherwise it stops and says to remove the sandbox (`sbx rm <name>`) so the next run creates it again. Toolchain setup waits (about five minutes) for apt's
locks, which a new sandbox holds while it starts.

- **One interface, three implementations.** Mestari asks where its agents and checks run only through the `Sandbox`
  trait in `sandbox.rs`, never by asking whether there is an `sbx`: it makes the command that runs a program, an
  agent reading its prompt on stdin, or a check's shell script in a worktree with the step's throwaway home and git
  identity; says where that throwaway `PAJA_HOME` is (one it keeps, or one made and removed on the host for each
  step); whether code inside can reach the person's files (so the deny-list hook must guard the agent's tool calls,
  and a run nobody confirms needs the person's leave, below); how it spells a host path; whether a builder session's
  transcript is still there to resume; what to tell the person when Claude Code inside isn't signed in; and its
  backend and why it was chosen. `Sbx` (`sandbox/sbx.rs`) is Docker Sandboxes: `sbx exec`, `sbx create`, the mounts,
  `.paja/setup` and the sandbox's own sign-in. `Host` (`sandbox/host.rs`) runs the command directly with
  `without_credentials`, a scratch home in the temporary folder, and the hook required. `Native`
  (`sandbox/native.rs`, below) runs agents as `Host` does and Vasara's checks under `bwrap`. `sandbox::start` returns
  the host for a choice of the host, and `sandbox::current` is the one the step entered (the host when none was). The
  choice itself (`chosen`, `choose`, `may_start`, passing it to a factory's children) is `sandbox/choice.rs`. A `forbid`
  rule in `.paja/structure` keeps `sbx` named in `sandbox.rs` and `sandbox/` alone.
- **Without Docker on Linux: the checks under `bwrap`.** The checks run the branch's tests and build scripts, the code
  most likely to do harm. Where there is no `sbx`, `Native` starts each check command under `bwrap` (bubblewrap), which
  confines it with the kernel's namespaces, with no daemon: the worktree, the step's scratch `PAJA_HOME` and the
  repository's git directory (the common directory a worktree's `.git` file leads to) writable at their own paths;
  `/usr`, `/bin`, `/sbin`, `/lib*` and `/etc` read-only (a symlink among them stays one); cargo's and rustup's sources
  and toolchains (`$CARGO_HOME/registry`, `$CARGO_HOME/git`, `$RUSTUP_HOME`, the hook's `deps`) and the folders of the
  programs `.paja/commands` lists (plus `sh` and `git`, after the system's) read-only; `$CARGO_HOME` itself an empty
  folder around its sources, so cargo's lock works and its configuration and credentials stay out; an empty `/tmp`
  with an empty home in it, gone when the check ends. Nothing else of the person's home and none of Paja's home is
  there. Its environment is `without_credentials`' variables and only what says where things are inside (`HOME`,
  `PATH` of those folders, `CARGO_HOME`, `RUSTUP_HOME`). Every namespace is new but the network's: checks fetch
  dependencies. `.paja/setup` doesn't run: the checks use the host's tools. Agent sessions still run on the host under
  the hook, since Claude Code needs the person's sign-in, so `Native` answers that code inside reaches the person's
  files, the hook guards the agents, and a run nobody confirms still needs the person's leave. The run's summary says
  "sandbox: checks (bwrap); agent commands: sandboxed". A check that needs something
  outside those folders (a database socket, a tool installed elsewhere) fails there; `paja run --check` names a check
  command whose program isn't under a readable folder. It is chosen on Linux only (`cfg!` in `native.rs`, not in its
  callers); macOS and Windows go on to the host. Not covered: the checks' network.
- **The agents' commands on the host.** On `Native` and `Host`, on Linux (`bwrap` and `socat`) and macOS, an agent's
  shell commands run in Claude Code's own sandbox. `sandbox/agent_commands.rs` decides where it applies (`confines`:
  not `Sbx`, not Windows, not on Linux with `PAJA_BWRAP=off`) and what the commands may read (`AgentReach`: the
  toolchain folders the `bwrap` checks read, and `~/.cargo/bin`; the token variables `host.rs` strips; the git
  directory). The git directory is `start_sandbox`'s, found once from the repository's path when the run starts and
  checked by `sandbox/git_dir.rs` (the check the `bwrap` checks' writable git directory also gets: a `HEAD` and
  `objects`, absolute, neither being nor holding the person's home or Paja's); `Host::start` and `native::start` hold
  the result in the run's `Sandbox` value (`Sandbox::agent_reach`), so `settings_on` reads nothing from a worktree's
  files. `mestari/agent/deny_list/confine.rs` owns Claude Code's settings for it, the `sandbox` part added beside the hook's
  `hooks` in `settings_on` (no network, no unsandboxed retry, every command through the hook, the home folder denied
  but for the worktree, the git directory and the toolchain, writes only there and in the scratch `PAJA_HOME`), and the
  self-test before the first agent of a process: a session working in a folder under the home folder, as worktrees
  are, whose command must write there, fail to write beside it and fail to read a canary beside it, else the step
  stops saying what to install or update. `paja run --check`
  runs it as "agent sandbox". `run.started` records `agent_sandbox`, and the summary says "agent commands: sandboxed".
  The file tools and hooks run outside it, so `reaches_host_files` stays true and `unattended-host` still decides.
- **What the code can reach.** Only what is mounted: the factory's `envs/` directory (the worktrees) and the
  repository's own `.git` directory, which commits in a worktree need (unless it is already under `envs/`, as an `init`
  agent's scratch repository is, which is then reached through that mount). The owner's `HOME`, its credential files,
  git's global and system configuration, the factory's event log, the hook's copy of the binary and the stamp are not in
  the sandbox. Code in it gets a throwaway `PAJA_HOME` in the sandbox's own `/tmp` and the same stripped git environment
  as on the host, and none of the host's environment variables.
- **Choosing the backend.** `sandbox::chosen` reads `PAJA_SBX` once per step. `off` or an empty value means the host,
  with no probe (`off`). Any other value names the `sbx` program (`set`), used as before. Unset, Paja looks for `sbx` on
  `PATH` (`sbx.exe` on Windows): found, it is used exactly as if `PAJA_SBX` named it (`detected`), after a probe (`sbx
  version`, then `sbx ls`, which needs the Docker engine, about 10 seconds in all, each in its own process group so a
  stuck daemon is killed with its children); not found, on Linux, `bwrap` (`PAJA_BWRAP` names it, `off` never uses
  one, unset looks on `PATH`) after a probe (`bwrap` running `true` with the profile's base, within the same limit):
  working, the checks run under it (`bwrap`); failing, the host, and the progress line says what the probe said, with
  a note when the system restricts unprivileged user namespaces (`bwrap_failed`); none, the host (`not_found`). The
  first progress line of the step says which and why, `paja run --check` reports the same, and `run.started` records it
  as `backend` (`sandbox`, `native` or `host`) and `backend_why` (`detected`, `set`, `bwrap`, `off`, `not_found`,
  `bwrap_failed`), as the step chose, so the log shows which runs ran on the host. A factory chooses once, before its first worker, and passes the choice to every worker and planner it starts, in
  `PAJA_SBX_PASSED` (the reason and the program; the child's `main` takes it out of its environment, so its agents and
  checks never see it, and `PAJA_SBX` stays as the person set it), so no worker runs on the host after another ran in the
  sandbox. The factory's own daily triage uses the same choice. A process that has used a detected `sbx` stops, rather than
  run on the host, when a later step finds none on `PATH`, and its run check fails the sandbox check. The probe can't
  tell whether Claude Code is signed in inside the sandbox; the first agent finds that out (see Signing in). Paja Desk
  passes its environment, `PAJA_SBX` included, to the runs it starts; it shows the backend in a run's output (the
  progress line) and in its Check (the run check's sandbox check), and a failing check stops it starting a run.
- **Fail closed.** `paja run` starts (creating, if needed) the sandbox before it touches the queue. If a sandbox was
  chosen (`set` or `detected`) and it can't start, or the probe fails, it stops with an error that says what to install,
  start or sign in to, and that `PAJA_SBX=off` runs on the host. It never falls back to running on the host, then or
  partway through. `bwrap` fails closed the same way once chosen: it is probed again before each check, and one that
  stops working, or that worked earlier in the process or that a factory passed down, stops the run (the item is parked
  with the error) rather than run the check on the host. On the host, `paja run` says so on stderr and runs as described above, behind the deny-list hook
  only. The sandbox is named `paja`; `PAJA_SBX_NAME` names another one (the real-`sbx` test uses it, so it never removes
  the person's own). `.paja/setup` runs with stderr merged into stdout, so a failure's last lines keep their order, and
  writes a progress line to stderr while it runs. Paja has no Docker dependency: with no `sbx` it runs on the host
  (unattended only when allowed, below), and its tests use a fake `sbx` (the smoke tests set `PAJA_SBX=off` and
  `PAJA_BWRAP=off` unless a test chooses otherwise, and clear `PAJA_SBX_NAME` and `PAJA_SBX_PASSED`, so a developer's
  own `sbx` is never used). The `bwrap` tests use the real one on Linux, which CI's Linux job installs, and are skipped
  with a message elsewhere.
- **Unattended on the host.** A run nobody confirms (`confirm` is false in `main.rs`: `--every`, `--yes`,
  `--stop-on-stdin`, or no terminal, which covers every run Paja Desk starts) starts with its agents on the host
  (`backend_why` `off`, `not_found`, `bwrap_failed`, or `bwrap`, which confines the checks only) only when the `unattended-host` setting is `allow`. Mestari asks the sandbox whether code inside can
  reach the person's files; when it can, the decision is `sandbox::may_start`, which takes whether the run is
  confirmed, why the backend was chosen and the setting, and returns go or the refusal; Mestari makes it with the
  pass's other checks, once the backend is chosen and before anything is claimed, so nothing is claimed on GitHub. The refusal (`mestari::HostRefused`) names both ways out, installing `sbx` or `paja settings set
  unattended-host allow`, and `PAJA_SBX=off` when that is why the host was chosen; `PAJA_SBX=off` alone never allows
  it, since it is easy to leave set and is not in the log. No wait changes it, so `--every` and a factory end with it
  (`is_fatal`) rather than trying again. A factory decides once, as it chooses its backend, for itself, its daily triage
  and its workers, which (`--worker`) aren't asked again. A single run that asks is the person's decision for that run.
  `paja run --check`'s sandbox check says, on the host, whether such runs are allowed or will be refused, with the
  same fix, as a warning. Each `run.started` of a run nobody confirmed records `unattended: true`.
- **The default branch's own protection.** What Paja reads from the default branch is only as trustworthy as the
  branch, so `paja run --check` asks the forge for the rules (`Forge::branch_rules`, `first_release_tag`,
  `tag_rulesets`) and judges them in `mestari/ready/protection.rs`. `GhForge` alone knows where GitHub keeps them
  (rulesets and classic branch protection, through `gh api`, and the active tag rulesets for `v*` tags), their JSON and
  gh's error texts, all in `forge/rules.rs`; it hands back typed `BranchRules` and `TagRuleset`s, or `RulesUnreadable`
  when it can't read them. What is missing is a function of those values: no pull request required, force pushes or
  deletion allowed, no required status check, classic protection that exempts administrators when no ruleset covers
  the branch, or required approvals, which would stop landing. Each is a warning, never a failure, and rules Paja
  can't read are a warning that says so. Paja changes no setting.
- **One step's sandbox.** The sandbox a step starts is in use for that step's agents and checks only, on the thread
  that runs it, and is put back when the step ends, an error included. So two calls at once in one long-lived `paja mcp`
  never start an agent in each other's sandbox, or with none once the other has finished.
- **Permissions.** Claude Code is always started with `--permission-mode auto`, with or without a sandbox; the sandbox
  image's default, `bypassPermissions`, and every weaker mode are never used. Auto mode is an extra layer, not a
  replacement for the deny-list hook, `--tools` or the turn caps. If a Claude Code rejects auto mode headless, the step
  fails closed with an error that says to update Claude Code and shows the CLI's own message; Paja never falls back to
  another mode. The deny-list hook is a host program and does not run in the sandbox, so there the sandbox is the
  guard; `--allowedTools`, GitGuard and the reset after a review still apply.
- **Registries.** `sbx`'s own allow list names some package registries without their subdomains (`nuget.org`,
  `maven.org`, `rubygems.org`, `hex.pm`, `dot.net`), so NuGet, Maven Central, RubyGems and Hex restores and the .NET
  SDK's download are blocked by default. `REGISTRIES` in `sandbox/sbx.rs` lists the hosts that leaves out (a test
  holds `docs/safety.md` to it); every start of one of Paja's sandboxes allows them for that sandbox alone (`sbx policy
  allow network --sandbox <name>`), before `.paja/setup` runs. `sbx` reports a host already allowed as covered and adds
  nothing, applies the rule to a running sandbox at once and removes it with the sandbox, so its policy is the only
  record. A failure is printed and the start goes on.
- **Toolchain.** The project installs what its checks need in `.paja/setup`, read from the default branch (never from
  the branch under review): a POSIX shell script that Paja runs inside the sandbox as the sandbox user, before any
  agent starts. If the sandbox has no `cc` or `curl`, Paja first installs `build-essential`, `curl`, `ca-certificates`
  and `git` through `apt` as root, because the sandbox user can't. The sandbox keeps the script's hash in its home
  (`~/.paja-setup-hash`), so the script runs once and again only when it changes. A script that exits non-zero stops
  the run, before the queue is read, with an error that holds the last lines of its output and says to fix
  `.paja/setup` on the default branch; agents never run in a half-set-up sandbox. Without `.paja/setup`, Paja checks
  for `cc`, `cargo` and `rustfmt` and installs what is missing (Rust through rustup, minimal profile with `rustfmt`
  and `clippy`); this repository's own `.paja/setup` does that, so the default is only a fallback. Every command
  run in the sandbox has `~/.local/bin` and `~/.cargo/bin` on `PATH` before the system's, so a script installs a
  toolchain as the sandbox user under `~/.local` and links its programs there. `paja init --new` and `paja project
  make` ask the init agent for such a script with a generated skeleton's programs (`init/toolchain.rs`), set up the
  sandbox the skeleton's agent and checks run in with it (`skeleton_agent`, `skeleton_checks`), and commit it as the
  project's `.paja/setup`. When a check fails in the sandbox, or a fixed script fails to run there, the init agent is
  shown, in a new session, the script and the failure (`init/repair.rs`) and may fix the script, at most
  `toolchain::MAX_REPAIRS` times; a changed script runs in the sandbox (its hash changed), is staged as `.paja/setup` in
  the index only (the folder's copy is checked out after the commit), and the checks run again. A script skips a
  toolchain only when the installed version is the one it pins, so a sandbox set up by an older script gets the new
  one. For a planned project (`init/planned.rs`) both the script's prompt and the skeleton's carry the plan's stacks,
  technologies and decisions as data: the script installs the toolchain version the plan names, the skeleton pins it in
  the stack's one version file (`global.json` for .NET), which the detection's CI setup step installs from, and the
  skeleton's modules have the plan's names. The new project's `.paja/high-risk` lists only the detected paths its
  files have (`files::skeleton_high_risk_file`); protected names stay, as they guard a file made later. On the host or under
  `bwrap` the script doesn't run (`Choice::runs_setup`), so no fix is asked for. A failure of the script itself
  (`sandbox::SetupFailed`) goes to the agent without its default-branch fix; other errors starting the sandbox stop the
  make. The sandbox has no system libraries a script could add, so a variable a program needs (.NET's
  `DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1`, as there is no ICU) comes from a wrapper script in `~/.local/bin`.
- **Builds.** Every command Paja runs in the sandbox through `Sbx::command` (agents and checks, in whatever directory
  they run) gets `CARGO_TARGET_DIR` set to a directory of its own on the sandbox's disk,
  `~/.cache/paja-target/<directory name>-<hash of its path>`, never the mounted worktree's `target/`. On a Windows host
  the mount loses files the compiler has just written (`rust-lld: cannot open ....rcgu.o`, `extern location ... does not
  exist`), and cargo's file locks there can't be relied on to keep two cargo processes in one target directory apart. So
  in the sandbox the worktree's `target/` stays empty: a check or script that needs build output finds it through
  `$CARGO_TARGET_DIR` (or `cargo run`), and a `build.target-dir` in `.cargo/config.toml` is overridden there. Each such
  directory holds `.paja-dir`, the directory it builds for, rewritten on every command. Whenever Paja starts the sandbox
  it removes the build directories whose directory is gone and in which nothing near the top (its marker, cargo's
  `debug/`) changed for an hour, so what a stopped run left doesn't fill its disk; it never follows a symlink there.
  Commands also get `TMPDIR` set to `.paja-tmp` in that directory, so the test folders of a test run that was stopped
  go with the build instead of filling the sandbox's shared `/tmp`. When an item's environment is freed while the sandbox
  is in use (an item landed, was parked or ended), the build directory of its worktree, its temporary folder with it,
  is removed at once (`mestari/item_env.rs`, `sandbox/worktree.rs`); so is it when a sync frees the environment of a
  closed, parked item, in the repository's sandbox if one is running (`mestari/sync.rs`). Another worktree's is never
  touched. Each command also carries a tag of
  its own step (`PAJA_STEP`, the worktree's directory name, Paja's process id and a count), which every process it
  starts inherits. When a check command or an agent's session ends, however it ended (`Sandbox::step_end`'s guard is
  dropped), Paja ends every process in the sandbox that carries that step's tag, also one that was handed over to the
  sandbox's first process, such as a `paja run --every` a stopped test left running; another step's or worktree's
  processes are never touched.
- **Signing in.** Sign in once for every sandbox with `sbx secret set anthropic`, or inside one: `sbx exec -it
  <name> claude`, then `/login`. When Claude Code in the
  sandbox reports it is not signed in, the item is parked with that command in the question, rather than failing as a
  check.
- **Why `sbx`.** Docker Sandboxes gives each sandbox a micro-VM with its own kernel, and works on Windows Home and Pro,
  macOS and Linux with one installer and no administrator account setup. A dedicated low-privilege user with ACLs, an
  AppContainer or a restricted token each need per-machine administrator setup on Windows that differs between Home
  and Pro, and none of them hides the owner's files from a process the way a separate VM does; bubblewrap and
  `sandbox-exec` don't exist on every platform Paja runs on. So Paja has one backend, used when it is installed.
- **Assumptions about `sbx`.** Everything Paja assumes about it is in `crates/paja/src/sandbox.rs`: `sbx exec`
  with `-w`, `-e` and `--`, `sbx create --name NAME claude PATH...`, that `sbx version` and `sbx ls` succeed when it
  and the Docker engine work, that a mounted path has the same absolute path inside the sandbox, and that `sbx exec -i`
  passes stdin through. It never returns when the program inside exits before reading all of its stdin, so a shell in
  the sandbox reads an agent's prompt to the end first and then becomes the agent, with the prompt on a here-document;
  the prompt is never written to a file the sandbox can reach. The command-line budget counts the whole `sbx` command,
  wrapping included.
- **Git in a worktree on Windows.** A worktree's `.git` file holds the host's path (`gitdir: C:/.../.git/worktrees/x`),
  which doesn't exist in the sandbox, and the sandbox's git (2.47) can't use relative worktree paths. So when the path
  needs translating, Paja passes the sandbox spelling of the worktree and its git directory in, and a `git` shim ahead
  of the real one on `PATH` adds `--git-dir` and `--work-tree` to git commands aimed at the worktree (current directory
  or `-C`, read past any other global options such as `-c k=v` or `--no-pager`, compared by identity, not spelling); a
  caller that chose its own work tree gets only `--git-dir`, and one that chose its own repository gets nothing added. A
  git directory passed this way reaches the processes git starts as `GIT_DIR` and `GIT_WORK_TREE`, so each is decided on
  its own, by identity (another spelling, a symlink or a mount path of the same directory counts): an inherited
  `GIT_DIR` that is the worktree's git directory is cleared for git commands aimed outside the worktree, and an
  inherited `GIT_WORK_TREE` that is the worktree is cleared for those and for another repository the caller chose, and
  so is an inherited `GIT_INDEX_FILE` in the worktree's git directory. A value naming any other directory is the
  caller's own and left alone; one set to the worktree's own, for any of the three, can't be told from git handing it
  down, so it is treated the same way. `clone` and `init` are never redirected, since they make a repository where their
  arguments say: a test that runs `git clone` from inside the worktree gets a clone of its own, not one aimed at the
  worktree's git directory, and the worktree's inherited `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE` are cleared for
  them. Only the subcommand as written counts, so an alias of them is redirected like any other command. A repository of
  its own inside the worktree (one a test made there: a `.git` file, a `.git` directory holding a `HEAD`, or a bare
  repository) is not the worktree, so git commands in it aren't redirected either; an empty `.git` directory, which git
  passes over, doesn't count. Cloning the worktree itself still fails in the sandbox, since git reads its `.git` file's
  host path. Git puts its own exec directory first on `PATH` for hooks and `!` aliases, so a git called there usually
  runs the real git, not the shim. A relative value is read, as git reads it, against the directory after any `-C`; git
  hands down absolute ones, except the `GIT_WORK_TREE=.` a hook gets, which a hook that runs git in another directory
  makes its own. A wrapper started under the shim (a check whose tests start the wrapper again, as Paja's own smoke
  tests do through a fake `sbx`) finds the shim first on `PATH`; it recognises it by its last line, `exec
  "$PAJA_REAL_GIT" "$@"`, which every release's shim ends with, and keeps the real git the outer shim runs. Only an
  absolute path counts as the real git. Before anything else, a shim whose real git is unset or is itself stops with
  exit 127 and the reason instead of running itself forever. The `.git` file on the host is never rewritten. Only the
  git found on `PATH` goes through the shim: a tool that calls git by absolute path, or sets its own `GIT_DIR`, bypasses
  it. The unit tests run the shim against a fake git on the host; the check against real `sbx` is manual. On Windows, in
  a sandboxed worktree, run through `sbx exec` the way Mestari does: `git status` and `git -c k=v -C <worktree> log -1`
  must succeed, `command -v git` must name `$HOME/.paja-shim/git`, and `git -C /tmp status` must not be redirected to
  the worktree.
- **Still open.** The sandbox covers only what Paja starts inside it: Paja's own git and `gh` run on the host with
  Mestari's credentials, so GitGuard still watches the shared git files, which the sandbox mounts read-write. The
  other worktrees under `envs/` are mounted too, so code in one worktree can reach another.

## MCP server

`paja mcp` serves the core as MCP tools over stdio (`env_*`, `work_*` and `log`), built on
the official Rust MCP SDK. Claude Code starts it from the project directory, so a tool's `repo` defaults to there. Each
tool returns the JSON the matching `paja --json` command prints, and a failure is a tool error whose text is
`{"error": "..."}`. `work_record` takes the same `number` and `repo` as `work_show` and returns an item's run record
(see [The run record](#the-run-record)), the JSON `paja --json work record` prints.

## CLI output

Under `--json` every command prints exactly one JSON value on stdout. Failures, usage errors included, carry an
`error` key and exit non-zero; `--help` prints `{"help": ...}` and `--version` prints `{"version": ..., "commit": ...}`.

## Paja Desk

Paja Desk (`desk/`, the `paja-desk` crate) is a Tauri 2 desktop app: a native window (WebView2 on Windows, WebKitGTK on
Linux) with a plain HTML, CSS and JavaScript front end in `desk/ui/`, so `cargo build -p paja-desk` builds all of it
with no npm step. Its Rust side depends on the `paja` crate and calls the same library functions as the CLI and the MCP
server, in-process, through Tauri commands that return the JSON `paja --json` prints: it is another door to the one
core. Desk keeps no state of its own. Everything it shows comes from replaying `$PAJA_HOME`'s event log, and any write
it makes later goes through the core and holds the home lock. The HTTP API, so Desk's view reaches a phone, comes after
v0.1.

The window opens at 1440×900 (the screen's size when that is smaller; `desk/tauri.conf.json` and `fit_window`), is
resizable, and is one screen with no window scroll above Carbon's large breakpoint (1056px): each region sizes to the
window and scrolls inside itself. It follows Carbon's UI shell, four regions whose rules are in
[`desk.md`](./desk.md) (Where things go): a header, a side navigation on the left, the page, and a side panel on the
right. It shows one repository at a time, or all of them: the repository switcher in the header picks one, or, when
Desk knows more than one, `all repositories`. With all, the board, the tiles, the header and the side panel add the
repositories up (`pool_board` of each, merged in `view.js`: every card names its repository, the columns, counts and
spend are sums, done is the newest 30 of all, and factories and feed lines name their repository); the Factory, Runs
and Events views, which show one repository's factory, are unavailable, and so are Start and Stop, until one is picked.
The navigation opens one page at a time beside the side panel: on top the views, **Board** (the default),
**Factory** (the factory, workers and next boxes), **Runs** and **Events**; at the bottom **Repositories** and
**Settings**, which are pages too. Under 1056px wide the navigation folds to its icons and the side panel moves under
the page. Each region of a view has its title above a body that scrolls inside itself, with no frame.

- **Header.** The product name, the repository switcher, the factory's status (`running`, `paused` or `stopped`), and the
  workers on an item of all it has (`1/4 working`, from `pool_board`); then the actions: `New work`, then `Start` (keep running, with
  the workers the factory keeps; or `Stop now` and `Stop after this step` while Desk's own factory runs, only `Stop now` once
  a stop after this step was asked; `Stop now` asks once, naming what it cuts off), in one row that never wraps. Which
  buttons show is `view.js`'s `barButtons`; their kinds and order are in [`desk.md`](./desk.md). Dialogs close on
  Escape or a click outside.
- **Page.** Above every page's title, inline notifications, stacked and pushing the page down: the core's error
  (with the text the CLI prints; an action's error can be dismissed, a refresh's goes with the next good refresh),
  `Needs you` while any item waits for the person (the first item and its question in one line, how many with more,
  and Open, which opens that item's card), a version mismatch and a usage pause (with Check usage now). Under the
  title of Board and Factory, figure tiles from `pool_board`: Needs you, Running, Ready, Landed today (the done cards
  landed on today's UTC day; `30+` when every done card the board returns landed today and there are more) and Spend
  today with yesterday's.
- **Board**: five columns, Backlog, Ready, Needs you (its heading marked with the warning colour and icon while it
  holds any), Running and Done, each a heading with its count over its cards. Every state Desk shows, here and in
  every view, is a status indicator from one vocabulary (`view.js`'s `status`: running, waiting, needs you, landed,
  failed, stopped, paused, each with a colour, an icon and a word; [`desk.md`](./desk.md), Status). A card, in a
  fixed order: the item's tag (linking to its issue), its risk and label tags (high risk, follow-up, blocked) and its
  status; its title, wrapped to three lines (the card's detail has all of it); a facts line with what applies of the
  stage and round and the worker (or `its own run`), what holds a backlog item back, what it spent in dollars and
  tokens, and how long a done item took; and for a running item the stage bar (one segment per stage, in the colour of
  its state's status, each named with its round in its tooltip, the bar named for a screen reader by where the run
  is). Done is a group that folds, newest first, saying how many of all it shows. A column with no card says what
  would appear in it. Clicking a card, or Enter while it has the focus, opens its detail in a dialog: the whole title,
  the stage bar, for an escalated item what it asks of the person (below), and the item's run view.
- **Side panel**, beside every page (under it in a narrow window), folded to its button and opened again by it:
  **spend** (today and yesterday in dollars, tokens in and out, then each usage
  window the latest step reported with how much is used, a bar, the limit Paja stops at (the repository's Kaava
  `limits`: the setting, else its `.paja/models` line, else the default; with all repositories shown, only a limit set
  in Settings, since the repositories' files may differ), amber and `at the limit` at or over it, and when it resets),
  **Workers**, with how many are up of all (each worker: its status, running, waiting while idle or stopped while
  down, the item and stage it is on, and twelve marks of the last hour, tall and green where it worked) and
  **Activity** (the feed, one line each: time, the item's tag and the change, its state before in words and the status
  after: `waiting → running`, `running → needs you`, `new → waiting`).

- **Runs**: two compact data tables, each row opening the item's detail from its first cell: the latest items that
  left a worker with their outcome as a status (`landed`, `needs you` for the core's `held`, `waiting` for one set
  waiting since, `failed` for an error) and how long ago, then the landed items with how long each took, what it
  spent and how long ago it landed.
- **Factory**: one station per part, in the order work flows, each a tile with its name, the count it holds as its
  number, what it does in a few words and the items it holds now, as tags with a line each: **Jono** (the queued items;
  items set `waiting` under them with what they wait for), **Ahjo** (the repository's environments from `pool_status`'s
  `envs`, with their port blocks), **Mestari** (workers building, fixing or landing, and what the agent does),
  **Vasara** (workers in checks or review, with which reviewer of how many reads the diff, and workers waiting for CI),
  **Posti** (the items that need the person, with the first line of each question; the needs-you status while above 0)
  and **Main** (`landed_last_day`, the items landed in the last 24 hours, and the last one); a station with nothing in
  it says what would appear there. At the bottom of the view, under the workers and next regions and below the fold, the
  **Kaava** region says what every agent works from and why: the default branch's commit, the files on it grouped by
  what they do for a run (what agents are told, what a change must pass, how work comes in and goes out), each as a
  count in plain words with the file's name, the model of each role, and, for the files that aren't there, what Paja's
  defaults set and what there is none of, from `paja kaava` (read when the repository changes, after a landing, and at
  most every five minutes, since it asks git and `gh`). A worker's part comes from its stage: `starting` is Ahjo,
  `build` and `land` are Mestari, `checks`, `review` and the `ci` step of `land` are Vasara. The events strip has a line
  for each `pool.admitted` (the worker and its files, or, for a failed plan, that its files are unknown and why) and
  each worker that ended on an error (`failed`, with the error). An event's part: `pool.admitted` is Jono, a `run.step`
  of checks, CI or a reviewer and `run.round` are Vasara, `run.escalated` is Posti, the rest Mestari. The stations,
  workers and next regions fill the view's height; the stations region is as tall as its stations up to 40% of it, past
  that its stations scroll inside it, and the rest is split equally between the workers and next regions; the view
  scrolls down to Kaava. A handle on each border between the view's three regions can be dragged to move height between
  the two regions beside it, moved with Up and Down when it has focus, or double-clicked to put back the default layout;
  no region goes below its title and about two lines, and the regions keep their shares when the window is resized.
- **Workers**, titled Workers with how many are busy of all and merging: a compact data table, a row per worker the
  factory keeps, with the columns item (the item's tag: a glyph and its number on its colour, opening the item's detail),
  title (cut with an ellipsis, with the files the worker
  holds under it: its plan's, and any its checked rounds edited, or, for a failed plan, `files unknown, runs alone`),
  status, part (the factory part holding it), doing (what it goes through, in plain words: `builder writes the change`,
  `reviewer 2 of 2 reads the diff`, `waits for CI`), round (`first`, `rework 1`, ...), review (the reviewers' verdicts
  while in review, one mark each), step and active (clocks for the step and the worker), tokens and cost (with a `+`
  while a running agent's cost isn't known yet), and a `−` that removes a worker. The worker holding the turn to land and
  those waiting for it say `merging`. An idle worker, and every worker while the factory is stopped, is `waiting`. Under the
  rows `Add a worker` adds one; both call `pool_workers` with one more or less (a running factory reads it on its next tick,
  a stopped one starts with it); busy workers beyond the count finish their item first, and the region says the factory is
  shrinking by that many (the core closes whichever worker frees first, so no row is named). The core's refusal (0 to 32
  workers) shows as the error notification. Clicking a row opens the item's card detail.
- **Next**, in the factory view, titled Next with how many are ready: the ready items (`ready`, waiting only for a free worker) with
  their files, then, dimmed, the items waiting for another reason and that reason, including items set `waiting` with
  what they wait for (from `factory status`; they never show under needs you).
- **Needs you**, in an escalated card's detail, on its Question tab under a line that says Paja needs the person's
  decision: the brief (what the item is, what happened, the decision), the raw question behind `Show the raw
  question`, the options as a radio group with the recommended one marked with why, and the answer field, which a
  picked option fills and the person may edit (the text survives refreshes); Send answer and requeue sends it. The
  talk with Mestari is the Talk with Mestari tab; its Use this answer fills the answer field. An item with no brief
  shows its full question. Escalated items whose issue is closed sit in a folded `Closed issues` group under the needs
  you column and open the same way (they aren't counted as needing the person). Nothing the person needs to read is
  cut. After an answer the card stays open and shows the item back in the queue.
- **Events**, the events view, with Desk's version and its `paja` beside its title: a compact data table of the
  newest `pool.*` and `run.*` events, newest at the bottom (kept scrolled there unless the person scrolled up), with
  time, the part that did it (`Jono` admits, `Vasara` checks and reviews and ends
  rounds, `Posti` asks the person, `Mestari` the rest), what happened (`admitted`, `step`, `round`, `landed`, `needs
  you`, `workers`), the item's tag and the detail.

Everything comes from `pool_status`, `pool_board`, `pool_events`, `work_list`, `repos`, `work_run` and `kaava` (and
`settings`, every minute, for the limits), read again every two seconds and whenever `events.jsonl` changes (polling
its size and time); only the open view is drawn. The commands run off the window's thread, and a refresh that finishes
late never draws over a newer one. Desk holds only the picked repository, the open page, card and dialog, whether done
is folded, the answers being typed, and the factory view's region sizes once the person drags them, only while the
window is open. The one thing it keeps across restarts is whether the side panel is folded, in the webview's
`localStorage`: how the window looks, never Paja's state, which stays in the event log. Numbers are monospace, right aligned and fixed width; durations read `7m 13s`
and tokens `2.6M`; each item number has a colour and a glyph picked from it. The screen is dark whatever the system's
theme. Keys `b`, `f`, `e` and `s` (the board, factory, events and settings pages), `n` (new work), `+` (add a worker)
and `y` (the first card that needs the person) do nothing while a text box has focus or a modal is open; Escape
closes a card or modal. What finished (filed, saved, added, answered) is a toast in the top right; what failed is an
inline error notification in the modal or page where it happened (`docs/design/desk.md`, Notifications). What is computed from the core's JSON (durations, token counts, file lists, colour tags and
glyphs, the workers, columns, tiles and notifications, the card and spend lines, the windows against the limits, the activity and
feed lines) is plain functions in `desk/ui/view.js`, tested by `desk/ui/view.test.js` under Node, which a test of
`cargo test -p paja-desk` runs (it is skipped, saying so, where Node isn't installed; CI's runners have it).

A card's run view is filled by `mestari::live` from the item's latest `run.started` on: the run's
environment, the round of three, the step it is in (role and model) with a clock since its `run.step`, each finished
round's verdict and what every step spent (tokens, cost, turns, time, from `run.round`), and the pull request once
`run.step` names it. The view is read again on every refresh, since a run that is killed writes no event. An active item that no `paja run` holds (its
`runs/<repo>@<number>.lock` is free or missing) shows as interrupted, not running; checking tries that lock and lets go
of it at once, without creating it, holding the home lock that `paja run` claims items under, so a claim never meets it.
A claim since the latest `run.started` means that run's steps aren't the current ones: a new `paja run` that hasn't
started yet shows an empty view, and an item claimed by hand (`paja work claim`, which no run resumes) shows as
claimed, unless a `paja run` holds the item: then only a run's own claim counts, so a hand claim under the run
that holds the item keeps that run's steps in the view. `paja work show` and its MCP tool add the same view as `run`
for an active item.

The person's two jobs are answering and writing work, and Desk does both through the core: an escalated item has a
talk box that calls `mestari::discuss` (as `paja work discuss`, with "Use this answer" on an answer Mestari offers) and an
answer box that calls `jono::answer` (as `paja work answer`: it records `work.answered`, queues the item and posts the
answer on the issue), and "New work" takes a repository, a title and a body, offers Write spec (`mestari::draft`, as
`paja work draft`, which replaces the words in the form with the drafted spec to edit; Write spec on a drafted spec
writes it again from the words quoted under its "Asked for as:", and the form is held while Claude writes), shows them
for approval, then calls `jono::file` (as `paja work file`: an issue with the work label). Both run where `gh` finds
the repository: the newest checkout Paja synced in or made an environment from for it that `gh` still names as that
repository (`jono::known_checkouts`, newest first, from the log's `work.checkout` and `env.created`
events, each folder once in its newest spelling; each sync records `work.checkout` with its checkout's top level, the nearest folder holding `.git` (its path's `..` parts folded first), when it
is another folder than the last one, and skips a path that isn't UTF-8; Desk asks `gh` about the newest three at most), else the directory Desk
started in when it is a checkout of that repository, else an error that says where to start. The repository list
shows the checkout by the same lookup, with each `gh` call limited to 10 s. When `gh` fails (offline, signed out,
rate-limited, timed out) rather than naming another repository, the row keeps the newest remembered checkout and
carries the error in `checkout_error`, which the window shows beside the path. Desk reuses a repository's answer for
30 s as long as its remembered checkouts are the same, so the refreshing window doesn't ask `gh` on every tick. The
person's text stays in the window across refreshes and errors. Desk's Tauri permissions
(`desk/capabilities/`, `desk/tauri.conf.json`) are high risk: the window may listen for Desk's events and open
`https://github.com/` links, nothing else.

Desk also starts and stops runs (`desk/src/runs.rs`). It lists every repository with a work item or a `work.checkout`
that the person didn't remove (`repo_remove`, as `paja repo remove`),
adds one by syncing in a checkout folder the person names, and shows `mestari::ready::check` for it. A run is the
installed `paja` as a child process (`paja run --once --yes` or `paja run --every <check-every>`, the setting's minutes,
5 by default, with `--stop-on-stdin`) in the repository's
checkout, so it is the CLI's run with its own lock and hook. "Stop after this step" and "Stop now" write `stop` and
`stop now` to its stdin; after "Stop now" Desk ends a `paja` still going 15 seconds later, with every process it started
(`platform::kill_with_descendants`: `taskkill /T` on Windows; on Unix it freezes the tree top down with `SIGSTOP`, found
with `ps`, and then kills it bottom up; a process already reparented away is out of reach), since a run's agents and
checks are in process groups of their own. The run's output goes to `desk/<owner>@<name>.log` in the home, not to a
pipe, so a run left going when Desk closes still has somewhere to write; Desk shows its end. Desk refuses to start a run
while `paja run --check` has a failing check, while its own run of the repository is going, while the repository's run
marker is held (a `paja run` started from a terminal, even one sleeping between items of `--every` or still starting,
which holds no item's run lock), or while any active item's run lock is held, probing the item locks under the home lock
as the run view does. Closing the window while Desk's runs are going asks whether to stop them or leave them running;
stopping sends each `stop now` and waits for them to end before Desk exits, ending a `paja` still going after the same
15 seconds the same way, so none is left stuck. The log file holds output only, never state.

The workers, panel and activity are the repository's factory, read from `pool::status` (workers with their item, stage, step,
round, reviewers' verdicts, time in step and on the worker, spend and admitted files; the worker landing and the merging
queue; what waits and why; what left a worker; since the factory started, its spend, landings, ready items and items held for
an answer) and the repository's newest `pool.*` and `run.*` events. Its worker count calls `pool::workers` (as `paja factory
workers`). `Start` runs `paja run --every <check-every> --workers N` with the worker count the factory keeps, the same way as a
run, and Desk refuses it while a factory already runs for the repository. The view keeps nothing of its own: everything it
shows is the event log's.

Desk is a workspace member but not a default one, since it needs the webview's development files to build (WebKitGTK
on Linux): plain `cargo build` and `cargo test` cover the core, and CI's `desk` job runs fmt, clippy and the tests
for `-p paja-desk` on Windows and Linux.

CI (`.github/workflows/ci.yml`) splits the core's tests across runners with `cargo nextest run --partition`, eight on
Windows and two on Linux, and checks on a pull request only what its files can affect: the first step of every job,
`.github/ci/affected.sh`, reads the files the pull request's merge commit changes, a moved file by both its paths.
Markdown and `LICENSE` outside `crates/`, `plugin/` and `desk/` run neither the core's checks nor Desk's, files under
`desk/` run only Desk's, and any other file runs both. A job whose files didn't change still starts and passes without
building, never skipped as a whole, since Mestari's CI wait reads a pull request's checks as GitHub creates them, and a
job that only started after another finished would let the wait end early. Every push to `main` runs everything.

Each `v*` release also builds Desk's installers with Tauri's bundler (the `desk` job in `release.yml`): NSIS on Windows,
an AppImage and a deb on Linux, unsigned for now (no macOS builds). The installer carries the `paja` built from the same
commit as a Tauri sidecar (`desk/tauri.bundle.json`, which only the release build merges in, names
`desk/binaries/paja-<target>`), next to `paja-desk`: in the install folder on Windows, which the NSIS hooks in
`desk/installer.nsh` put on the user's `PATH`, and in `/usr/bin` from the deb. The installed app is named "Paja"
(`productName`: the install folder, the Start menu shortcut, the uninstall entry, the desktop entry and the installers'
names); its executable stays `paja-desk`, so it never clashes with `paja.exe` in the same folder, and its identifier
stays `paja.desk`, so its data folder survives the rename. Up to 0.6.0 the product was "Paja Desk": the NSIS hook
before installing says so (unless silent or passive), runs that install's uninstaller silently, which closes the old
app and takes its folder off `PATH`, and stops the install if that fails; the deb conflicts with and replaces the
`paja-desk` package. Either way an upgrade leaves one install. Desk's activity strip header runs that
`paja` (next to its own executable, else on `PATH`) with `--json --version`, shows its full path (a bare name is looked
up on `PATH`), and warns when its version differs from Desk's; a test keeps `desk/tauri.conf.json`, Desk's crate and the
core's crate at one version.
