# From Paja to Leima: the plan

Written on 19 and 20 December 2026. The charter is [`leima.md`](./leima.md). This is the order of work from Paja as a
factory to a repository that builds only Leima, with the factory kept aside in `archive/`. The owner decided on 20
December 2026 to go all the way, without a trial.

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

## Phase 2: no trial

The first version of this plan had a trial here: one milestone of another project built without the factory, before
anything was archived. On 20 December 2026 the owner decided to go on without it.

The archive work is the first real use of Leima instead. #949 and #950 are made in plain sessions with the Taito
skills and landed with `leima land`. What the trial would have measured is watched during that work:

- nothing lands without the checks, the reviews its risk needs, and the owner's approval where the standard asks for
  it;
- a step that has to be explained to a session more than once is a gap in a skill, and becomes an issue;
- anything the factory gave that is missed is written down. Each is a new issue for Leima, something to wait for from
  the harness, or a reason to move that part back out of the archive.

## Phase 3: archive the factory

Starts when phase 1 has landed. Nothing is deleted. The factory is moved aside into `archive/`, where it is kept as it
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

1. **Stop new factory work.** Close the held Codex issues (#910, #911, #913 to #918) with a pointer to the charter.
2. **Move Desk** (#948). It depends on nothing else and the factory builds it.
3. **Move this repository's standard to `.leima/`** (#956). The factory builds it; its own files stay in `.paja/`
   until step 5 takes them.
4. **Cut the last factory release.** One ordinary release of everything, named in the README as the last with `paja`.
   The owner tags it.
5. **Move the factory's plugin, evals and own files** (#949). From this step on the factory no longer builds this
   repository.
6. **Move the core** (#950), after Leima's own tests have moved out of it (#952). The root workspace then builds Leima
   only.
7. **Rename and rewrite.** The docs are rewritten around the five parts and everything built is named `leima` (#957).
   The owner renames the repository on GitHub.
8. **Release Leima 1.0.** The owner tags it.

There is no step for exporting the factory's records. Each item's run record is already a comment on its pull request,
and this repository never published transcripts, so nothing is lost when the event log's reader stops being built.

The other project Paja builds moves on its own schedule: the owner runs the `setup` skill there, and it needs no change
here.

Steps 5 to 7 are made in plain Claude Code sessions with the Taito skills and landed with `leima land`. Each touches
the workspace file, the CI workflows or the standard, so each waits for the owner's approval.

**Undoing it:** until step 7, moving a folder back and restoring its workspace entry and CI job brings it back as it
was.

## What stays the owner's throughout

- Approving every boundary and high-risk change.
- Branch protection on the public repository, which is still off.
