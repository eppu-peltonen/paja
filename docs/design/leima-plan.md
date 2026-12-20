# From Paja to Leima: the plan

Written on 19 and 20 December 2026. The charter is [`leima.md`](./leima.md). This is the order of work from Paja as a
factory to a repository that builds only Leima, with the factory kept aside in `archive/`, and the point where the
owner decides whether to go all the way.

## Phase 1: build Leima inside Paja

The factory builds these as ordinary issues. After each one Paja works as before; Leima gains a part.

| Issue | Leima gains | Depends on |
| --- | --- | --- |
| #936 | The crate, with the hook (Portti) moved into it | #930, #931 |
| #937 | One reader for the standard (Kaava), in `.leima/` or `.paja/` | #936 |
| #938 | `leima check` (Vasara) for a session, a person and CI | #937 |
| #939 | The hook in a session the person started, and notes of which session wrote what | #937 |
| #940 | `leima review`, `leima approve`, and the rule for when a review counts | #939 |
| #941 | `leima land`, the one way to merge, and its record | #938, #940 |
| #942 | `leima init` and `leima doctor` | #941 |
| #946 | The skill library (Taito): `setup`, `plan`, `build`, `review`, `land` | #942 |

#938 and #939 can be built at the same time. #912 (the Codex hook format) can land any time after #936, and #919 (use
from inside Codex) after #942.

The first seven each touch a high-risk or boundary file, so each waits for the owner's approval. #946 touches neither.

**Worth having even if the work stops here:** Paja's standard becomes usable from a plain Claude Code session, the
hook and the gate are in one small crate that is easy to review, and a repository on a free GitHub plan gets a merge
gate that doesn't depend on Mestari.

## Phase 2: the trial

One milestone of a second project that Paja has been building, built without Mestari. The owner runs it; it needs no
issue.

1. In that project, run `leima init` on a branch, review what it wrote, and land it. `leima doctor` must pass.
2. Pick a milestone of about the size of one Paja has already built there, so there is something to compare with.
3. Build it with Claude Code and the Taito skills alone: `plan` to split it into issues, `build` in a session per
   issue, `review` in a separate session, `land`. Note each time a step had to be typed out because no skill covered
   it.
4. Stop Paja's own factory runs on that project for the trial, so the two don't mix.

**Measure**, for the trial and for the comparable Paja milestone:

- the owner's time: minutes spent starting, unblocking and approving;
- wall-clock time from first issue to last landing;
- usage, as far as each side reports it;
- rounds per change, and how many changes landed without a fix round;
- defects found after landing, in the two weeks that follow;
- how often Leima refused something, and whether each refusal was right.

**The trial passes when** all of these hold:

- no change landed without the checks, the reviews its risk needed, and the owner's approval where the standard asked
  for it;
- the owner's time is no more than with Paja;
- defects found after landing are no more than with Paja;
- nothing the owner relied on in Paja was missing with no substitute. Each thing missed is written down;
- the skills carried the process: no step had to be explained to a session more than once.

**If it fails**, the list of what was missed is the result. Each item is either a gap in Leima (a new issue),
something the harness will get (wait, and repeat the trial later), or a reason to keep that part of the factory.

## Phase 3: archive the factory

Only after the trial passes. Nothing is deleted. The factory is moved aside into `archive/`, where it is kept as it
was, not built, not released and not maintained.

### What goes to the archive and what stays

| Stays (built and released) | Goes to `archive/` |
| --- | --- |
| `crates/leima` (Kaava, Portti, Vasara, Leima) | `crates/paja`: Mestari, Jono, Ahjo, Posti, Huolto, the sandbox, settings, usage, the event log, the MCP tools |
| `plugin-leima/` (Taito) | `plugin/`, the factory's plugin |
| `.leima/`, the standard | `desk/`, Paja Desk |
| The docs of the five parts | The factory's docs, its evals, its CI and release jobs, and its own files from `.paja/` (`models`, `labels`, `setup`, `huolto`, `open`) |

### The rules of the archive

- **It is a folder in this repository,** with the same paths under it as before (`archive/crates/paja`,
  `archive/desk`, `archive/plugin`, `archive/docs`), so history follows each file with `git log --follow`.
- **It is not built.** The root workspace has `crates/leima` only and excludes `archive`. CI has no job for it, the
  release builds none of it, and `leima check` does not judge it: the structure rules that held the factory move there
  with it.
- **It can still be built by hand, as it was.** The archive has its own `Cargo.toml` and the lock file of the day it
  moved, with its `leima` dependency pinned to the last release that had the factory. It does not follow Leima after
  that.
- **It is frozen.** `archive/` is on the boundary list, so a change there needs the owner's approval. No fixes are
  made in it; a part that is wanted again is moved back out and brought up to date, as a new issue.
- **`archive/README.md` says** what each part was, the last release that shipped it (where the `paja` binaries and
  Desk installers stay downloadable), how to build it by hand, and that it is not maintained.

### The steps

Steps 5 to 7 are #948, #949 and #950; the last two are re-checked against the code when their turn comes. The others
become issues then.

1. **Stop new factory work.** Close the held Codex issues (#910, #911, #913 to #918) with a pointer to the charter.
   Say in the README that the factory is going to the archive.
2. **Cut the last factory release.** One ordinary release of everything, named in the README as the last with `paja`
   and Desk. From here on, releases build `leima` only.
3. **Move both repositories to `.leima/`.** The trial's project first, then this one. The factory's own files stay in
   `.paja/` until step 6 takes them.
4. **Publish what the record needs to outlive the factory.** Export each landed item's run record from Paja's event
   log to the records branch once, so nothing is lost when its reader stops being built.
5. **Move Desk** (#948). `desk/` to `archive/desk/`, out of the workspace; its CI job and its release job go with it
   as files. One pull request, moves only.
6. **Move the factory's plugin, evals and own files** (#949). From this step on the factory no longer builds this
   repository. `plugin/` to `archive/plugin/` and out of the marketplace file, leaving `plugin-leima/` as the only
   plugin; the evals that test the factory; `.paja/`'s remaining files.
7. **Move the core** (#950). Before it, any test of Leima that still lives in the core moves to `crates/leima`.
   `crates/paja/` to `archive/crates/paja/` in one pull request, with the factory's docs. Leima names nothing in Paja,
   so nothing has to be untangled first; the check before merging is that the root workspace builds and `leima check`
   passes without it. The archive gets its own workspace file and lock file here.
8. **Rename.** The repository becomes `leima`, the binary is `leima` only, and the docs are rewritten around the five
   parts. The glossary keeps one line for each retired name, marked "archived".
9. **Release Leima 1.0** and update the other project's CI to it.

Steps 6 and 7 (and step 5, unless it went early) are made in plain Claude Code sessions with the Taito skills and
landed with `leima land`: the first real work done the new way, in the repository that defines it. Each touches the
workspace file, the CI workflows or the standard, so each waits for the owner's approval.

**Step 5 can go early.** If Desk is not needed during the trial, Desk can move to the archive before the trial ends;
nothing else depends on it. The factory builds it in that case. Everything else waits for the trial's result.

**Undoing it:** until step 8, moving a folder back and restoring its workspace entry and CI job brings it back as it
was.

## What stays the owner's throughout

- Approving every boundary and high-risk change.
- The decision after the trial. Phase 1 commits to nothing.
- Branch protection on the public repository, which is still off.
