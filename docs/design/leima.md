# Leima: charter

Settled on 19 and 20 December 2026. The order of work and the archiving of the factory are in
[`leima-plan.md`](./leima-plan.md).

## What Leima is

Leima defines what "done and allowed to land" means for a repository, and enforces it the same way whichever agent or
person wrote the change.

A hallmark (Finnish *leima*) is the stamp put on finished work that passed inspection. Leima makes nothing. It
inspects, stamps, and keeps the record of why.

It has two layers. The skill library (Taito) is the workflow: how work goes from an idea to a change ready to land. The
`leima` binary stays underneath as the part that can't be talked out of the rules.

## Why

Paja is a factory: it starts agents, queues work, manages worktrees and sandboxes, and paces usage. Agent harnesses
(Claude Code, Codex) now do more of that with each release, and each release makes some of Paja's own machinery
unnecessary. Of about 90,000 lines in Paja's core, about 60,000 are the factory (Mestari, Ahjo, Jono).

What a harness does not give is the owner's standard, enforced. A rule given to an agent as text is a request. Leima is
the part that holds.

## Principles

1. **Enforce; don't ask.** Every rule in Leima is checked by a program. A rule that can only be asked for belongs in
   the repository's instructions file, not in Leima. Taito is the workflow and carries no rule of its own: where a
   skill says "don't", a `leima` command already refuses it.
2. **Harness-neutral.** Leima knows each harness's hook and tool-call format, and nothing else about it. It starts no
   agent and reads no agent's output stream.
3. **The standard is read from the default branch.** A change can't loosen the rules it is judged by.
4. **Fail closed.** Input Leima can't read, a check it can't run and a rule file it can't parse all mean "no".
5. **Small.** One binary, no service. If a harness gains a feature Leima has, Leima's copy is removed.
6. **General.** The rules describe professional software production (tested, reviewed in proportion to risk, small
   changes, no secrets), not one project's habits. Project specifics live in the project's files.

## The parts

| Term | What it is | Comes from |
| --- | --- | --- |
| **Kaava** | The standard: the rule files a repository carries. Checks, structure rules, protected files, high-risk paths, the boundary list. | `.paja/` files, `hook.rs`, `structure.rs`, `decide.rs` |
| **Portti** | The gate during a session. A hook the harness calls before each tool call; it refuses commands and writes the standard forbids, and notes which session wrote what. | `hook.rs`, `hook/` |
| **Vasara** | The checks. Runs the repository's check commands and structure rules on a commit and gives one verdict. The same command runs when a session wants to stop, and in CI. | `mestari/checks.rs`, `structure.rs` |
| **Leima** | The stamp. Decides whether a change may land: Vasara passed on that commit, the reviews its risk requires are in and are independent of the author, and the owner approved any boundary change. Writes the record. | `mestari/decide.rs`, `mestari/land.rs`, `mestari/boundary.rs`, `mestari/publish.rs`, `forge.rs`, `redact.rs` |
| **Taito** | The skills. A plugin of short instructions a harness loads, one per step: `setup`, `plan`, `build`, `review`, `land`, started by the person, and `writing-specs` and `fixing-checks`, loaded by the model. Each ends by naming the next step. | new; the issue format comes from the factory plugin's `spec` skill |

Commands: `leima hook`, `leima check`, `leima review`, `leima approve`, `leima status`, `leima land`, `leima kaava`,
`leima init`, `leima doctor`.

## What Leima does not do

- Start, resume or stop agent sessions, or choose their models.
- Split work into issues, queue it, or decide what is built next. The `plan` skill tells the harness how to split
  work; the harness does it and the person approves the list.
- Create worktrees or sandboxes.
- Track usage windows or cost.
- Run the reviewer. It requires a review and checks who gave it; the harness or a person does the reviewing.
- Provide a desktop app.

## How it is used

- **Claude Code:** `leima hook` as a `PreToolUse` hook, `leima check` as a `Stop` hook, both set in the repository's
  settings.
- **Codex:** the same two commands through Codex's hooks.
- **CI:** `leima check` is the required job on every pull request.
- **Landing:** `leima land` is the only way a change merges. Where GitHub can protect the branch, branch rules require
  the CI job. Where it can't (a private repository on a free plan), Portti refuses every other way to merge.

## The workflow

`setup` once per repository. Then `plan` → `build` → `review` → `land`, with `build` and `review` in different
sessions because a review counts only from a session that wrote nothing. The person starts each step and runs
`leima approve` themselves. Work done without the skills lands the same way if it meets the standard.

## Where it lives

A second crate, `crates/leima`, in the Paja repository. Paja builds it as ordinary issues. Code moves from
`crates/paja` with its tests; it is not rewritten. `crates/paja` depends on `crates/leima`, so the running factory
exercises it from the first day. Taito is a second plugin, `plugin-leima/`, beside the factory's `plugin/`.

## Decisions

1. **The name is Leima.** `leima` was free on crates.io and npm on 19 December 2026.
2. **The folder is `.leima/`, with `.paja/` read when there is no `.leima/`.** A repository with both is an error.
   Paja's own files (`models`, `labels`, `setup`, `huolto`, `open`) are not part of the standard and stay in `.paja/`
   while the factory lives.
3. **A review is independent when Portti saw its session write nothing.** Portti notes, per harness session, every
   write it allowed. `leima review` gives a verdict on one commit from inside a session; it counts when that session
   has no write noted and made no commit on the branch. A change on a high-risk path needs a second review from
   another maker's harness, or the owner's. The owner's own verdict is `leima approve`, which Portti refuses in every
   session.
4. **Stamps are local; the record is published.** Verdicts, check results and the session notes live in the
   repository's git directory, outside the worktree, where Portti lets no agent write. `leima land` reads only those.
   What it decided and why is published as one comment on the pull request, redacted as Paja's comments are. A session
   on another machine (a cloud session) can't stamp for this one; that is out of scope until someone needs it.
5. **Posti is not a part of Leima.** "The owner must decide" is a line in the pull-request comment and a
   `needs-owner` label, and `leima land` says what it waits for. Notices are the harness's and GitHub's job.
6. **The skills are a part of Leima, named Taito, and add no enforcement.** They exist so the person doesn't retype
   the process in each session. They are not on the high-risk list, because weakening a skill can't weaken what the
   binary enforces. A step that needs more than one screen of instructions is the harness's job, not a skill's.
7. **The factory is kept, not deleted: it goes to `archive/`.** That is a plain folder with no term of its own, where
   Mestari, Jono, Ahjo, Posti, Huolto, Desk and the factory's plugin are moved once Leima's parts have landed. It is
   not built, released, checked or maintained; it is frozen behind the owner's approval; and it can be built by hand
   as it was on the day it moved. The retired names keep their meaning and are marked "archived" in the glossary. The
   steps are in the plan, phase 3.
8. **There is no trial.** The first plan had one milestone of another project built without the factory before
   anything was archived. On 20 December 2026 the owner decided to go on without it. The archive work itself is the
   first real use of Leima, and what is missed from the factory during it becomes an issue.

## What this means for open work

As of 20 December 2026:

- **Keep:** #912 (the Codex hook format, which becomes part of Portti) and #919 (use from inside Codex).
- **Hold:** #910, #911, #913 to #918. They teach the factory to run Codex, which is the part being handed to the
  harness. #917 touches Desk, which goes to the archive.
