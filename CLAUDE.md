# Paja

Paja is a software factory that builds itself. This file is the harness (Kaava) for agents working on Paja's own code.
The design is in `docs/` (start at `docs/index.md`); `docs/glossary.md` names the parts (Jono, Kaava, Posti, Mestari,
Ahjo, Vasara, Huolto, the standing check of the whole codebase, Paja Desk). Use those names in code, docs and commit
messages. When a change alters the design, update
the matching file in `docs/design/` in the same pull request.

## Commands

Run all three before saying a change is done; CI runs the same checks, with the tests split across runners by `cargo
nextest`.

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

These cover the core only. A change to the core's public API also has to build Paja Desk, which CI's `desk` job
does: where WebKitGTK (Linux) or WebView2 (Windows) is available, run `cargo clippy -p paja-desk --all-targets -- -D
warnings` and `cargo test -p paja-desk` too.

Agents Mestari starts are the exception: Vasara runs all three on their commit after they finish, and nothing lands
unless they pass there. Before committing, such an agent runs `cargo fmt --all --check`, `cargo clippy --all-targets
-- -D warnings` and the tests that cover what it changed (`cargo test <name>`), not the whole suite; it runs `cargo
test` whole only when it can't tell which tests cover the change, and then once. A failure unrelated to the change is
not reproduced by running the suite in a loop or under load: fix it when the cause is clear from the output, otherwise
report it with a `PAJA-PROBLEM:` line. Its final message says which tests it ran.

Try the CLI against a throwaway home so you never touch real state:

```sh
PAJA_HOME=$(mktemp -d) cargo run -q -- --json env create demo
```

In PowerShell on Windows: `$env:PAJA_HOME = (New-Item -ItemType Directory (Join-Path $env:TEMP (New-Guid))).FullName;
cargo run -q -- --json env create demo`.

Agents Mestari starts already have a throwaway `PAJA_HOME`, and Paja's deny-list hook doesn't let them set it. They
try read-only commands such as `cargo run -q -- --json work list`, and leave `env create`, which adds a worktree to
the real repository, to the smoke tests.

## Layout

- **Dependency order**, lowest first; a module names only modules before it, and `forbid` rules in `.paja/structure`
  hold it at zero: `platform`; `events` (with `events/compat.rs` and `events/repos.rs`), `home`; `sandbox`, `hook`,
  `gh` (runs `gh`), `redact` (secrets and local paths out of text), `comment` (a public comment's text), `design`
  (Paja's design rules and rules for agents), `run` (the `run.*` event names, `StepUsage`); `ahjo`; `forge` (Jono's
  interface to GitHub); `jono`; `settings`, `usage`, `structure`; `posti`; `mestari`; `kaava`, `describe`; `init`,
  `mcp`, `main`. Move what two modules need below both.
- `crates/paja/src/design.rs`: Paja's design rules and rules for agents, which Mestari gives its builder, reviewers,
  spec writer and surveyor in their prompts and which are never written into a project's `CLAUDE.md`; high risk.
- `crates/paja/src/events.rs`: the append-only event log, the core's only source of truth.
- `crates/paja/src/home.rs`: the state directory (`$PAJA_HOME`, default `~/.paja`) and its lock.
- `crates/paja/src/ahjo.rs`: environments, i.e. git worktrees with their own port blocks.
- `crates/paja/src/jono.rs`: the work queue, imported from GitHub issues with the work label (`paja` here; `gh`,
  or `$PAJA_GH`). `jono/claims.rs` is the claim comments: their wording, whose count, and who wins a claim race.
- `crates/paja/src/forge.rs` and `forge/`: the `Forge` trait Jono and landing ask GitHub through, and `GhForge`, the only
  code that knows `gh`'s arguments, JSON, error texts and `PAJA_GH`; high risk. Jono's and landing's tests use the in-memory forge
  in `forge/fake.rs`; `forge/setup.rs` is what `paja init` and `--connect` ask `GhForge` (a repository by name, the clone
  protocol, a label).
- `crates/paja/src/sandbox.rs` and `sandbox/`: where agents and checks run, behind the `Sandbox` trait; high risk. `sandbox/sbx.rs`
  is Docker Sandboxes (`Sbx`), `sandbox/host.rs` the host (`Host`, with `without_credentials` and the scratch home);
  only these name `sbx`.
- `crates/paja/src/mestari/`: `paja run`, the build, check, review and land loop for one work item. Only the high-risk
  parts are listed in `.paja/high-risk`: `mod.rs` (the round loop, main's configuration, the risk tier, the verdicts),
  `checks.rs` (Vasara's checks, run through the sandbox in use), `decide.rs` (the loop's rules: what a round does next,
  from what its last phase found; no process, file or clock), `resume.rs` (where a stopped run goes on, and whether an
  earlier approval still holds), `review.rs` (the review prompt and its blockers, and the schema of a reviewer's
  answer), `agent.rs` (`claude()`, the hook
  settings and self-test, the sandbox glue, `GitGuard`), `arbiter.rs` (the arbiter agent that settles an escalation
  before it reaches the person, the few rules that overrule it, and `paja work discuss`, the person's read-only talk
  with Mestari about an escalation; `arbiter/second.rs`, the second arbiter that reads an answer that may change a test
  or a check), `land.rs` (landing and escalation; `land/ci.rs`, the wait for CI, and `land/ci/mode.rs`, `.paja/ci`),
  `environment.rs` (an item's environment change, `.paja/setup` and the CI toolchain version as a reviewed pull request
  of its own, made by `environment/change.rs`), `boundary.rs` (an approved change that
  touches the safety boundary waits for the person at its merge; their approval, read from the log), `item_env.rs` (the
  environment an item's run works in), `triage.rs` (`paja triage`: an agent closes duplicate and already-fixed
  follow-ups), `detect.rs` (the `init` agents' sandboxes and tool lists), `plan.rs` (`paja pool plan`: the planning
  agent's read-only tools, its sandbox and its checkout of the default branch, and the files an item will touch, which
  the pool admits it by, and whether it is high risk), `spec.rs` (`paja work draft`: the read-only agent that turns the
  person's few words into a spec issue before filing, its tools and its checkout), `survey.rs` (`paja huolto`, and
  `paja survey`, its `design` axis: the read-only agent that reads the default branch along one axis of `.paja/huolto`,
  its paths against its standard, given the structure report and churn, and lists the problems it finds, after which
  the propose step (`huolto/propose.rs`) drafts at most three proposals citing them; its tools and its checkout;
  `survey/given.rs` is what it is given, `survey/due.rs` when each axis is due and `huolto/issues.rs` files each
  proposal as an unlabelled `Huolto:` issue), `huolto.rs` (Huolto's prompt and schema; `huolto/axes.rs`, the only
  reader of `.paja/huolto`), `publish.rs` (the run record as one redacted comment on the item's pull request or
  issue, kept up to date; `record = off` in `.paja/open` turns it off) and `records.rs`
  (with `sessions = full`: each agent step's transcript, rendered from its stream, redacted failing closed, capped, and
  pushed under a lease to the orphan branch `paja-records`; `run.transcript`). `usage.rs` (what a step spent),
  `progress.rs` (stderr text), `follow_ups.rs`, `builder.rs` (the builder's prompt, question and answers), `pool.rs`
  (`paja run --workers`: workers, each a `paja run --item` of its own; `pool/admit.rs`, the pool's choice of which
  items to admit and plan), `interview.rs` (`paja project`: Mestari's planning interview for a new project, its
  prompt, schema and agent call on the `interview` role with no tools; `interview/tree.rs`, the `interview.*` events
  replayed into the tree of decisions and the pure rule of what comes next; `interview/coverage.rs`, the spec's parts
  and the check that the plan covers them), `live.rs` (where a run is, read from the
  log),
  `record.rs` (`paja work record`: an item's run record, read from the log), `board.rs` (`paja pool board`: each item as
  a card in the column of its state, with its stages and spend) and `ready.rs` (`paja run --check`: whether each part is
  ready for a run) are normal risk. Outside `mestari/`, `init/generate.rs` (the programs a generated skeleton's agent
  may run), `init/toolchain.rs` (the script that installs them in the sandbox, committed as `.paja/setup`),
  `init/repair.rs` (the skeleton's checks, and the init agent's fixes of that script when one fails) and
  `init/start.rs` (a run's setup, which merges the setup pull request with no reviewer) are high risk
  too.
- `crates/paja/src/structure.rs` and `structure/`: Vasara's structure check (`paja structure`), high risk. The rules
  in `.paja/structure` judged as a ratchet: a file over budget fails when it is new, was within the budget on the
  default branch or grew; a `forbid` rule fails when the lines its regex matches rise in number over the tree. What
  was already so there and didn't get worse is `inherited`.
- `.paja/checks`, `.paja/structure`, `.paja/high-risk`, `.paja/boundary`, `.paja/models`, `.paja/commands`,
  `.paja/protected`, `.paja/labels`, `.paja/open`: Vasara's check commands, its structure rules (`file-lines <most lines> <path glob>...`,
  `forbid <path glob> [!<path glob>...] <regex> -- <fix>`, `skip-from <regex>`), the high-risk
  path prefixes, the safety boundary's path prefixes (same format; each must be high risk too), the model per agent
  role, the programs agents may run besides local git (`review <program>` for reviewers too; `cargo` when missing), the
  names of the check configuration files agents may never write (one per line; Rust's names when missing), the
  repository's `work`, `follow-up` and `needs-answer` issue labels (`factory`, `factory-follow-up` and
  `factory-needs-answer` when missing) and how much of each agent session is published (`sessions = summary`, an
  account in the run record; `full`, also a transcript on `paja-records`; or `off`; `summary` when missing).
  `paja run` reads them from `main`, never from the branch under review. `.paja/huolto`, read from `main` too: Huolto's
  axes (`axis <slug>`, then `paths <glob>...`, `rules <path>[#<heading>]` and `measure findings` or `measure command
  <program> <args>...`; the `design` axis alone when missing). `.paja/quick`, read from `main` too: the checks cheap
  enough to run each time a builder stops, one command per line, which a builder's `Stop` hook (`paja hook --stop`,
  `mestari/agent/deny_list/stop.rs`) runs with the structure rules, sending the session back on a failure; no hook
  when missing.
- `.cargo/config.toml`: git settings for every process `cargo test` and `cargo run` start (no CRLF warnings on
  Windows, no automatic `git maintenance`).
- `crates/paja/src/hook.rs`: the deny-list hook (`paja hook`) every agent Mestari starts runs under. It allows local
  git and the programs Mestari passes from `.paja/commands`, refuses writes to the built-in names and those from
  `.paja/protected` (`hook/protected.rs`), and fails closed.
- `crates/paja/src/posti.rs`: Posti, the notices that tell the person a run needs them (desktop, `PAJA_NOTIFIER`,
  a push URL), each recorded as `notify.sent` or `notify.failed`.
- `crates/paja/src/settings.rs`: Paja's settings (`paja settings`, Desk's Settings), the person's choices for the
  machine (usage limits, how often a kept-running Paja checks for work, notifications), kept as `settings.set` events,
  and per repository the model each agent role runs on over `.paja/models` (`settings.model` events).
- `crates/paja/src/mcp.rs`: `paja mcp`, the same core functions as MCP tools over stdio; `mcp/args.rs` holds each
  tool's arguments.
- `crates/paja/src/describe.rs`: the text `paja settings`, `paja triage`, `paja huolto` and `paja survey` print without
  `--json`.
- `crates/paja/src/platform.rs`: what differs between Windows and Unix. Paja runs natively on both; keep
  `std::os::unix`, `/`-only paths and `sh` assumptions out of the other modules' non-test code. Every program the
  core or Desk starts is made with `platform::command`, which keeps Paja Desk from opening a console window for each
  one on Windows; `clippy.toml` bans a bare `Command::new` outside tests, the build script and the smoke test's fake
  tool.
- `crates/paja/src/main.rs`: the `paja` CLI. Library code lives in the modules, not here.
- `desk/`: Paja Desk, a Tauri 2 app (`paja-desk`) that calls the core in-process; `desk/ui/` is plain HTML, CSS and
  JavaScript. Not a default workspace member: build and test it with `-p paja-desk` (on Linux it needs WebKitGTK's
  development packages). Its Tauri permissions (`desk/capabilities/`, `desk/tauri.conf.json`) and its installer
  (`desk/tauri.bundle.json`, `desk/installer.nsh`, which edits PATH) are high risk. Desk follows the design system in
  `docs/design/desk.md`: `desk/ui/tokens.css`, loaded before `desk.css`, holds its tokens and loads the fonts bundled
  in `desk/ui/fonts/`; the tokens' values come from `desk/carbon/gray-100.json`.
- `crates/paja/tests/smoke.rs`: end-to-end test that drives the real binary. Its fake `gh` and `claude` are shell
  scripts; on Windows `crates/paja/examples/fake_tool.rs` runs them, so run the whole `cargo test`, which builds it.
- `evals/`: harness evals that run headless Claude Code (need a signed-in `claude`; not run in CI).
- `docs/`: the design and operator docs, routed from `docs/index.md`.

## Rules

- **State lives only in the event log.** Never add a second store that can disagree with it. Derive current state by
  replaying events. Never rewrite or delete events; change the envelope only with a migration that keeps old logs
  readable.
- **Every write holds the home lock** (`Home::lock`), so sequence numbers and port blocks are never handed out twice.
- **Every command supports `--json`** and prints exactly one JSON value on stdout, errors as `{"error": "..."}`.
  Agents and Paja Desk depend on this. Three exceptions: `paja mcp`, whose stdout is the MCP protocol (each tool
  returns the same JSON as the matching command); `paja run --every`, which prints one JSON value per line, one per
  item, for as long as it runs; and `paja hook`, which Claude Code reads by exit code and stderr only (it is Claude
  Code's hook, so it has no MCP tool). `paja run`, with or without `--every`, also writes progress lines to stderr.
- **The CLI and the MCP server are two doors to one core.** New behaviour goes in the library modules and is exposed
  through both, with the same JSON shape.
- **Errors say what to do.** Include the path, name or command involved and the fix when there is one.
- **Test behaviour end to end.** New CLI behaviour gets a case in `tests/smoke.rs` that runs the real binary.
- **Checks stay out of reach of the change they judge.** A change that fixes a failing test must not edit that test;
  Vasara's rules and scenarios are read from `main`, never from the branch under review.
- **Small changes.** One concern per pull request.
- **This repository is public.** Never commit secrets, private links, personal details or internal hostnames. A
  test that needs a token-shaped string (`ghp_…`, `Bearer …`, a JWT) builds it at run time from parts, never writes it
  as one literal, so secret scanners have nothing to flag.
- **Docs describe Paja, nothing else.** `docs/` and other Markdown cover only how the system works and what agents
  need to work in it. Leave out references to other projects, research, and notes on inspiration or lineage. A
  standard the code follows is named where it is followed.

## Design rules

How code is shaped; each rule's reason and test are in [`docs/design/canon.md`](docs/design/canon.md). A change keeps
them in the code it adds or edits. Code already on `main` that breaks them is listed in the canon and is not a reason
to break them again.

1. **One owner per decision.** A file format, a tool's output, a wire shape or a policy number is known to one module.
2. **An interface is narrower than what it hides.** Private unless a caller needs it; no `use super::*` of another
   module's insides.
3. **Decisions don't depend on mechanisms.** Deciding code takes and returns data; processes, files, network, clock
   and environment sit at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** Typed values where data enters; a closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function.
6. **Units stay small enough to hold in the head.** Functions, parameter lists and files keep their budgets; split by
   responsibility, and values that travel together become one type. Clippy holds a function to 100 code lines
   (`too_many_lines`), 7 parameters (`too_many_arguments`) and its `cognitive_complexity` limit (`clippy.toml`; test
   code is exempt). A function already over a limit on `main` carries `#[expect(clippy::<lint>, reason = "<its
   split>")]`; a new function over a limit is split, never given an expectation, and an expectation goes only by
   fixing the function, which removes the attribute in the same change (clippy fails on one no longer met).
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision
   to hide; no pass-through layers.
8. **Make room first.** Reshape with behaviour unchanged, then change; never append to a unit already over budget.
9. **What a machine can check, a machine checks.** Mechanical rules live in `.paja/structure` or the linter; never
   suppress a check to pass it.
10. **Tests go through the interface.** Test the public surface; decisions without the world; end-to-end proves wiring.

## Desk rules

What every change to Paja Desk's screen (`desk/ui/`) keeps; the detail is in
[`docs/design/desk.md`](docs/design/desk.md).

1. **Tokens only.** Every colour, type size and spacing comes from `desk/ui/tokens.css`; no raw value, no token of
   Paja's own.
2. **Components from the doc only.** Use a component as `docs/design/desk.md` writes it; one that isn't there is added
   to the doc, from Carbon, in the same pull request first. Never a one-off style.
3. **One primary action per view.** At most one in a page and one in a dialog; the header's run button belongs to
   the shell, appears on every page and isn't counted against the page's one primary.
4. **Colour means state or action.** The support colours for state, the interactive colour for action, never
   decoration.
5. **A control goes in the region the doc gives its kind.**
6. **The doc changes with Desk.** A change to how Desk looks or is laid out updates `docs/design/desk.md` in the same
   pull request.

## How changes land

No human reviews pull requests, with one exception, the safety boundary below. The person sets intent, approves specs
and answers escalations; agents review and land code.

- **Every change** needs green CI and an independent reviewer agent that did not write it. The reviewer reads the
  diff cold, against the spec or issue, and decides whether it lands.
- **High-risk changes** pass a stricter gate instead of waiting for a person: two independent reviewer agents who
  must agree, plus the full eval suite once it exists. High risk means anything touching sandbox and secrets
  handling, the deny-list hook, landing and revert logic, Vasara's rules, the harness evals, or the event log's
  format (`events.rs`). Automation decides the tier from the files a change touches.
- **The safety boundary waits for the person.** A change that touches a path in `.paja/boundary` on `main` (the
  files that set what an agent may do: the hook, the sandbox, how agents start, the check and program lists,
  `.github/`) is reviewed as high risk, then, with CI green and before the merge, escalates with reason `boundary`.
  Only the person answers it, never the arbiter: `approve` lands that very commit on the next run without building or
  reviewing it again, while the branch is still at it; any other answer sends it back to the builder.
- **Escalate, don't wait.** If reviewers disagree, a check can't decide, or a change would weaken a check, the
  arbiter decides it: every technical question (tests, checks, CI, guard files, merge troubles) is settled by agents,
  with a second arbiter's look where an answer may change a test or a check. Only a question that is the person's
  (product or domain intent the issue leaves open, scope, secrets, actions outside the repository, their preference,
  a run of hours of machine time the issue asks for) goes to Posti (until Posti exists: a comment on the issue or pull
  request) as an intent decision, with options and a recommendation. Details: `docs/design/landing.md`.
- **Review converges.** At most five review rounds per change. Every finding in the change (bug, risk, missing test,
  design, nit) is fixed in that change: the reviewer's findings go back to the builder as the next round's feedback,
  and the change lands when a round leaves nothing to fix. No follow-up issue is filed. At round five an open blocker
  (a bug in what the issue asks for, a security hole the change opens, a broken rule, missing tests, or a design rule
  the change breaks, named with its place and its fix) escalates; any
  other open finding, and a real bug in code the change doesn't touch, is listed in the pull request and the change
  lands. A re-review reads the fix and checks the earlier findings are settled (high risk: the whole change). Each
  review runs in its own fresh session. Details: `docs/design/landing.md`.
- **Until Paja's own reviewer runs (build step 3)**, Claude does the review and landing for these hand-built seed
  pull requests under the same rules.
