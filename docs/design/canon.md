# Design rules

Part of Kaava. [`landing.md`](./landing.md) says how a change is checked and landed; this file says how the code a
change adds should be shaped. The builder follows these rules, and the reviewers hold each change to them. In any
project Paja works in, its agents are given the same ten rules in their prompts (`design.rs`), in words that
fit any project; the project's own `CLAUDE.md` doesn't carry them. Each rule
has three parts: the rule, why it holds, and the test that decides whether a change keeps it.

A change keeps the rules in the code it adds or edits. Code already on `main` that breaks them is listed at the end,
under [Where Paja breaks these today](#where-paja-breaks-these-today), and is not a reason to break them again.

## 1. One owner per decision

**Rule.** Anything that can change on its own (a file format, an outside tool's output, a wire shape, a policy number)
is known to one module. Other modules ask that module; they don't know the answer themselves.

**Why.** A decision known in two places changes in one and goes stale in the other. The event log's file format is
owned by `events.rs`, the deny-list's allowed programs by `hook.rs`, the port blocks by `ahjo.rs`: when one of them
changes, one file changes and nothing else disagrees with it.

**Test.** If it changed, would more than one module change?

## 2. An interface is narrower than what it hides

**Rule.** A module's public surface says what it does in the caller's terms. Everything is private unless a caller
needs it. No wildcard import of another module's insides. A caller never depends on call order, field layout or which
tool sits behind the interface.

**Why.** Each name a module exposes is a promise its inside can't break. `platform::command` is one function that
hides how a program is started on Windows and on Unix; a caller doesn't know a console window is being suppressed. A
`use super::*` does the opposite: the child sees every private helper of its parent, and the parent can no longer
change one without reading every child.

**Test.** Can the inside be rewritten without touching a caller?

## 3. Decisions don't depend on mechanisms

**Rule.** Code that decides (what runs next, whether a change lands, which tier a change is) takes data and returns
data. Code that acts (starts processes, reads and writes files, talks to the network, reads the clock or environment
variables) sits at the edge, behind an interface the deciding code owns. Dependencies point from the edge inward, and
modules form no cycle.

**Why.** A decision mixed with `git`, `gh` or `claude` calls can only be tested by faking the world, so its branches
go untested. `is_high_risk(path, prefixes)` in `mestari/` takes two values and returns a bool: every case is a one-line
test. A cycle between two modules makes them one module with two names; neither can be understood or changed alone.

**Test.** Can the decision be tested with no process, file, network or clock?

## 4. Outside data is parsed once, at the edge

**Rule.** JSON, command output, environment variables and file text become typed values where they enter. Inside,
nothing reads a raw key or compares a string from a closed set; a closed set is an enum.

**Why.** A raw key read in ten places is a wire shape owned by ten modules (rule 1), and a typo in one is found at run
time, if at all. A typed value is checked once and then can't be wrong. Jono's `Status` is an enum (`Queued`,
`Active`, `Landed`, `Escalated`, …): code that matches on it is told by the compiler when a state is added, and no
code can hold a status that doesn't exist.

**Test.** Can an illegal state be written down? Is a raw key read outside the module that owns the shape?

## 5. State is named

**Rule.** Work that moves through stages is a set of named states and transitions, not one long function steering by
flags and mutable locals.

**Why.** A run goes from build to check to review to land, with rounds, escalations and resumes in between. When those
stages live as booleans and counters in one function, the only way to know what can happen next is to read all of it,
and a resumed run has to reconstruct the locals. Named states can be listed, logged, resumed and tested one
transition at a time.

**Test.** Can the states and transitions be listed from the types?

## 6. Units stay small enough to hold in the head

**Rule.** Functions, parameter lists and files have budgets, set on the default branch. A unit over budget is split by
responsibility, never by line count. Values that travel together become one named type.

**Why.** A reader, person or agent, can only judge a change against the code it can hold at once. A function with
eight parameters is usually one or two missing types: the same group of values is passed down call after call, and
each call site can pass them in the wrong order. Splitting by line count only moves the problem into a second unit
with the same mixed job.

**Test.** Is the unit within budget? If it was split, does each part have one job it can be named by?

## 7. An abstraction pays for itself

**Rule.** An interface is added only where there is a second implementation (a test's fake counts), a volatile
outside dependency, or a decision to hide. No layer that only passes calls through, no interface with one
implementation that hides nothing, no option nobody asked for. Three similar lines are better than the wrong
abstraction.

**Why.** Every layer is one more place a reader has to look. The fake `gh` and `claude` in `tests/smoke.rs` are why
those tools sit behind something replaceable; a wrapper around a function that is called once, with the same
arguments, buys nothing. This rule keeps rules 2 and 3 from being applied by adding layers where none are needed.

**Test.** If it were deleted, would anything get harder?

## 8. Make room first

**Rule.** When a change doesn't fit the structure, first reshape the structure with behaviour unchanged, then make
the change. A new case is never appended to a unit that is already over budget.

**Why.** The easiest place to add a case is the end of the function that already handles the others; done every time,
that is how one function grows to a thousand lines. Reshaping first keeps the two risks apart: the reshaping is
checked by the tests that already pass, and the new behaviour is checked on code that has room for it. A reshaping
too big for the change is its own pull request (CLAUDE.md: one concern per pull request).

**Test.** Does the change add to a unit that was over budget before it? Is behaviour changed in the same step that
moves code?

## 9. What a machine can check, a machine checks

**Rule.** A rule with a mechanical form is in `.leima/structure` or the linter, not left to judgement. A change never
suppresses a check to pass it; a rule is changed on the default branch as its own change.

**Why.** A reviewer's attention is the scarcest check Paja has; spending it on what a linter can count leaves less for
what only a reviewer can judge. A suppression added to pass a check is the change weakening the check that judges it,
which Paja's rules forbid (checks stay out of reach of the change they judge).

**Test.** Does the change add an `#[allow(...)]`, a skipped test or a loosened limit? Could the rule it relies on be
checked mechanically?

## 10. Tests go through the interface

**Rule.** A unit is tested through its public surface; a test that needs the inside shows the interface is wrong.
Decision logic has tests that run without the world. The end-to-end test proves the wiring, not every branch.

**Why.** A test bound to the inside breaks when the inside is rewritten (rule 2) and says nothing about what a caller
sees. Decisions tested without processes or files (rule 3) run in milliseconds and cover every branch;
`tests/smoke.rs` drives the real binary with fake `gh` and `claude` and proves the parts are connected, which no unit
test can.

**Test.** Does the test reach past the public surface? Is a decision's branch tested only end to end?

## Where Paja breaks these today

Code on `main` that breaks the rules. Each entry is removed by the change that fixes it; none is a reason to break the
rule again.

- **`use super::*` in `mestari/`** (rule 2): the submodules of `mestari/` import their parent's insides wholesale.
- **Event payloads read by raw key** (rule 4): modules across the core read `e.data["..."]` instead of a typed payload
  owned by the module that writes the event.
- **`verdict: String`** (rule 4): `ReviewVerdict`, `RulingVerdict` and `RoundVerdict` (`run/verdict.rs`) type
  the reviewer's, the arbiter's and a round's verdicts; `live.rs` and `record.rs` still hold a round's verdict as
  the string they show, and `triage.rs` keeps its own.
- **`git` and `gh` started from policy code** (rule 3): the steps around the round loop (`mestari/`'s arbiter,
  triage, planner and the rest) and `init/` start the tools themselves instead of asking an edge interface. Jono and
  landing (`mestari/land.rs`, the repository's settings and workflow check in `mestari/mod.rs`,
  `mestari/follow_ups.rs`) ask GitHub through `forge::Forge` and start no `gh`; `paja triage`, `paja init`,
  `paja run --check` and the run record (`mestari/publish.rs`) still start `gh`. Mestari's steps ask Claude Code
  through `mestari::session::Agent` and start no `claude`; the round loop and the landing (`mestari/mod.rs`,
  `land.rs`) ask the branch through `mestari::vcs::Vcs` and start no `git`.
- **Two ways to find a branch's open pull request** (rule 1): landing asks `Forge::open_pull_request` (`gh pr
  view`), and Paja's setup asks `GhForge::open_pull_request_from` (`gh pr list`), which also leaves out a fork's
  branch of the same name and can name the base. Landing moves to the second, and the first goes.
- **The `#[expect(clippy::too_many_lines | cognitive_complexity)]`** (rule 6): the functions over
  clippy's budgets when the budgets were switched on, each with the split it needs as its reason. No function in
  `mestari/` is over the argument budget: a step takes the run's `Scene` first, and what else travels together is a
  named type (`Session`, `Account`, `Reviewing`, `Allowed`, `Resumable`). `#[expect]` fails
  once its lint no longer fires, so fixing a function removes its attribute, and `.leima/structure` keeps the count of
  suppressions from rising.
