# Overview

Paja is a software factory: it takes work from GitHub issues, runs Claude Code agents on it in isolated
environments, verifies the result and lands it. It builds new projects from their first commit and takes over existing
ones equally well, and it is built by itself.

Its heart is a headless core that holds environments, work, specs and orchestration. Everything else connects to it
through one interface: Claude Code (desktop or CLI) for working hands-on, and the CLI for watching and steering the
fleet (Paja Desk, the desktop app that did that, is archived in `archive/desk`). Claude Code is also the worker that
writes the code, so Paja never reimplements an agent.

## Principles

- **Runs natively on Windows.** Windows is a first-class platform, as is Linux: Paja builds, tests and runs on each
  without WSL or a VM, and CI runs on both. macOS isn't built, tested or released. Platform differences (home directory,
  private files, the shell for checks, hook quoting) live in one module, `platform.rs`; the rest of the core is the same
  everywhere. Shell commands use the POSIX shell that Git for Windows brings, which Claude Code on Windows needs too.
- **One core, many front ends.** The core has no UI of its own. A CLI with JSON output, an MCP server and an HTTP API
  are three doors to the same functions, so Claude Code and scripts all see the same state.
- **Claude Code does the coding; the core does the plumbing.** Workers are Claude Code runs started headless
  (`claude -p` as a subprocess of the Rust core) inside an environment the core prepared. The core decides what runs
  where; Claude Code decides how to write it.
- **Humans decide what, agents decide how.** People set intent, approve specs and their acceptance criteria, and
  answer escalations about intent. Every technical question, a test or a check included, is an agent's to settle, so
  the factory doesn't stop to wait for a person on one unless the arbiters can't settle it (an item that keeps
  escalating, or an arbiter that couldn't run). Nobody reviews pull requests: agents and checks decide whether
  code lands. See
  [landing.md](./landing.md).
- **Verification is the product.** A change counts only when it boots and passes end-to-end checks, before and after
  it reaches `main`. A separate, skeptical evaluator grades the running app against the spec, and some scenarios stay
  hidden from the builder so tests can't be gamed. Checks stay out of reach of the change they judge: Vasara loads its
  rules and scenarios from `main`, never from the branch, and a fix can't edit the test that proves it.
- **Open intent, open process.** Open means more than open code: for every change, the intent (the spec issue and its
  acceptance criteria) and the process (the plan, each agent session, Vasara's checks, the review rounds and their
  findings, escalations and their answers, failures and reverts) are published next to the code and linked from it, so
  anyone can see why a change exists and how it was judged, not only what it is. The record goes wherever the code goes,
  so a private repository keeps it private, and it is redacted the same way as pull request descriptions and issue
  comments (see [landing.md](./landing.md)). Today the pull request description carries the findings a change landed
  with and the issue carries escalations and their answers; the full record, rendered from the event log, is not built
  yet (see [build-order.md](./build-order.md)). The principle holds for the projects Paja builds and for Paja itself,
  whose harness (`CLAUDE.md`, `.paja/`, hooks, evals) lives in its repository like any other code. Contributions follow
  from this: since nobody reviews pull requests and Paja builds a change from a spec, an outside contribution is most
  useful as an idea, a spec or a harness improvement, and it becomes work when the person gives it the work label.
- **Every failure teaches the harness.** Each revert, escalation or human fix becomes a proposed harness rule or
  check, adopted when the eval suite shows it helps. The harness is tested like code: a suite of real chunks reruns
  whenever a prompt, skill, hook or the model changes, and a change that lowers the pass rate is rejected. On each
  model upgrade, harness pieces that no longer help are pruned.
- **Measure outcomes, not activity.** Every run is recorded in the append-only event log. From it Paja counts human
  minutes, first-pass acceptance, fix loops, reverts, cost and lead time per chunk.
- **Two modes, one door.** Pairing (a person and Claude Code, hands-on) is for exploration and unclear work; the queue
  is for work that can be specified. A pairing session turns its findings into a spec in one step.
- **Small batches.** Each chunk has a diff-size budget; an oversized chunk is split, not built.
- **Plain code for plumbing.** Scheduling, routing and gating are deterministic code; LLMs do the judgment work inside
  steps.
- **New or existing projects alike.** A project's Paja files (`.paja/` and `CLAUDE.md`) live in its own repository, on
  its default branch. Paja reads them from there, never from the branch under review, so a change can't loosen the
  checks that judge it. A new repo gets them from its first commit and an existing one gets them in one pull request.
