# Paja

Paja is a software factory that builds itself. This file is the harness (Kaava) for agents working on Paja's own code.
The design is in `docs/` (start at `docs/index.md`; `docs/design/architecture.md` has the map of the source tree).
Use the part names `docs/glossary.md` gives (Jono, Kaava, Posti, Mestari, Ahjo, Vasara, Huolto, Paja Desk) in code,
docs and commit messages, so one thing has one name everywhere. A change that alters the design updates the matching
file in `docs/design/` in the same pull request, so the design never describes code that is gone.

## Commands

Run all three before saying a change is done, since CI runs the same checks:

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

They cover the core only. A change to the core's public API also has to build Paja Desk, which CI's `desk` job does:
where WebKitGTK (Linux) or WebView2 (Windows) is available, run `cargo clippy -p paja-desk --all-targets -- -D
warnings` and `cargo test -p paja-desk` too. On Windows run the whole `cargo test`, since it builds the
`fake_tool` example the smoke test's fake `gh` and `claude` run through. Agents Mestari starts run the checks their
prompt names instead, since Vasara runs all three on their commit.

Try the CLI against a throwaway home so you never touch real state:

```sh
PAJA_HOME=$(mktemp -d) cargo run -q -p paja -- --json env create demo
```

In PowerShell on Windows: `$env:PAJA_HOME = (New-Item -ItemType Directory (Join-Path $env:TEMP (New-Guid))).FullName;
cargo run -q -p paja -- --json env create demo`.

Agents Mestari starts already have a throwaway `PAJA_HOME` (the deny-list hook keeps them from setting one). They try
read-only commands such as `cargo run -q -p paja -- --json work list` and leave `env create` to the smoke tests, since
it adds a worktree to the real repository.

## Rules

- **State lives only in the event log**, so there is one answer to what is true. Derive current state by replaying
  events; never add a second store that can disagree with it. Never rewrite or delete events, and change the envelope
  only with a migration that keeps old logs readable, since a home's log outlives the release that wrote it.
- **Every write holds the home lock** (`Home::lock`), so sequence numbers and port blocks are never handed out twice.
- **Every command supports `--json`** and prints exactly one JSON value on stdout, errors as `{"error": "..."}`, so
  agents and Paja Desk can parse it. Except: `paja mcp` speaks MCP (each tool returns the matching command's JSON),
  `paja run --every` prints a line per item, and `paja hook` answers by exit code and stderr. Progress goes to stderr.
- **The CLI and the MCP server are two doors to one core**, so they never disagree: new behaviour goes in the library
  modules and is exposed through both, with the same JSON shape.
- **Errors say what to do** (the path, name or command and the fix), since their reader hasn't the code open.
- **Test behaviour end to end**: new CLI behaviour gets a case in `tests/smoke.rs`, which runs the real binary.
- **Paja runs natively on Windows and Unix**, so `std::os::unix`, `/`-only paths and `sh` assumptions stay in
  `platform.rs` and test code. `clippy.toml` bans a bare `Command::new`; use `platform::command`.
- **The modules keep one dependency order**, so no two form a cycle: `forbid` rules in `.paja/structure` hold it (the
  order is in `docs/design/architecture.md`, Units). Move what two modules need below both.
- **Checks stay out of reach of the change they judge**, so no change passes by loosening its own judge. A change that
  fixes a failing test doesn't edit that test; Mestari reads `.paja/` from `main`, never from the branch under review.
- **Small changes**, one concern per pull request, so each is reviewed cold and reverted alone.
- **This repository is public**, so never commit secrets, private links, personal details or internal hostnames. A
  test that needs a token-shaped string (`ghp_…`, `Bearer …`, a JWT) builds it at run time from parts, so secret
  scanners have nothing to flag.
- **Docs describe Paja, nothing else**, so every line bears on the code: no references to other projects or research,
  no notes on inspiration or lineage; a standard the code follows is named where it is followed.

## Design rules

How code is shaped; [`docs/design/canon.md`](docs/design/canon.md) gives each rule's test and lists the code on `main`
that breaks one, which is no reason to break it again.

1. **One owner per decision.** A file format, a tool's output, a wire shape or a policy number is known to one module,
   so a change to it changes one place.
2. **An interface is narrower than what it hides.** Private unless a caller needs it, so the inside can change without
   its callers; no `use super::*` of another module's insides (a `forbid` rule counts them in `mestari/`).
3. **Decisions don't depend on mechanisms.** Deciding code takes and returns data, so every branch is tested without
   the world; processes, files, network, clock and environment sit at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** Typed values where data enters, so nothing inside reads a raw key; a
   closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function, so
   they can be listed, resumed and tested one at a time.
6. **Units stay small enough to hold in the head**, since a change is judged against what a reader can hold. Split by
   responsibility; values that travel together become one type. `clippy.toml` and `.paja/structure` hold the budgets:
   a new function over one is split, never given an `#[expect]`, and one on `main` loses its expectation by being fixed.
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision
   to hide; no pass-through layers, since each is one more place to look.
8. **Make room first.** Reshape with behaviour unchanged, then change, so each step is checked on its own; never
   append to a unit already over budget.
9. **What a machine can check, a machine checks**, so review is spent on judgement. Mechanical rules live in
   `.paja/structure` or the linter; never suppress a check to pass it.
10. **Tests go through the interface**, so a rewrite of the inside keeps them: the public surface, decisions without
    the world, end to end for the wiring.

## Desk rules

What every change to Paja Desk's screen (`desk/ui/`) keeps; the detail is in
[`docs/design/desk.md`](docs/design/desk.md).

1. **Tokens only**, so the look changes in one place: every colour, type size and spacing comes from
   `desk/ui/tokens.css`, with no raw value and no token of Paja's own; `.paja/structure` holds it.
2. **Components from the doc only**, so every page reads the same: use a component as `docs/design/desk.md` writes
   it; one that isn't there is added to the doc, from Carbon, in the same pull request first. Never a one-off style.
3. **One primary action per view**, so the next step is never in doubt: at most one in a page and one in a dialog.
   The header's run button belongs to the shell and isn't counted against the page's.
4. **Colour means state or action**, so a colour always tells the person something: the support colours for state,
   the interactive colour for action, never decoration.
5. **A control goes in the region the doc gives its kind**, so the person finds it where they found the last one.
6. **The doc changes with Desk**: a change to how Desk looks or is laid out updates `docs/design/desk.md` in the same
   pull request, so the doc stays what the next change is built from.

## How changes land

No person reviews pull requests except at the safety boundary; the person sets intent, approves specs and answers
escalations, and agents review and land code. Mestari enforces this; the details are in `docs/design/landing.md`.

- **Every change** needs green CI and an independent reviewer agent that did not write it, reading the diff cold
  against its issue. **High-risk changes** (the paths in `.paja/high-risk`) need two reviewers who agree instead.
- **The safety boundary waits for the person**, since a change that loosens what an agent may do loosens it for every
  later run. A change touching a path in `.paja/boundary` on `main` is reviewed as high risk, then escalates with
  reason `boundary` before its merge. Only the person answers it, never the arbiter: `approve` lands that very commit
  while the branch is still at it; any other answer sends it back to the builder.
- **Escalate, don't wait.** Technical questions (reviewers disagree, a check can't decide, a change would weaken a
  check) go to the arbiter. Only the person's questions (intent the issue leaves open, scope, secrets, actions outside
  the repository, their preference, hours of machine time) go to them, with options and a recommendation.
- **Review converges** in at most five rounds, each review in a fresh session. Every finding in the change is fixed
  in that change, and no follow-up issue is filed. At round five an open blocker escalates; any other open finding,
  and a real bug in code the change doesn't touch, is listed in the pull request and the change lands.
- A pull request built by hand outside `paja run` is reviewed and landed by Claude under the same rules.
