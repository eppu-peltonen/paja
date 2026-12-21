# Troubleshooting, updating and uninstalling

The errors a newcomer is most likely to meet, with the message as Paja prints it (`<...>` stands for a value Paja fills
in) and what to do. For installing, see [`setup.md`](./setup.md).

## Errors

### `gh` is not installed, signed in, or can't reach the repository

```text
running `gh` (install the GitHub CLI and run `gh auth login`)
```

```text
`gh api repos/{owner}/{repo}/issues?state=open&labels=<label>&per_page=100` failed in <checkout>: <gh's message>; check `gh auth status` and that this checkout has a GitHub remote
```

Install the GitHub CLI, run `gh auth login`, and run Paja from a checkout that has a GitHub remote. Check with
`gh auth status`. The account must be able to push to the repository and merge its pull requests; if landing stops at
``gh pr merge <pr>`` with a message from GitHub about permissions or branch protection, give the account those rights (or
loosen the protection that blocks a squash merge) and answer the item, as below.

### `claude` is not installed or not signed in

```text
running `claude` (install Claude Code and sign in)
```

```text
Claude Code's sign-in was refused; run `claude` and sign in again (or check ANTHROPIC_API_KEY), then answer the item to
run it again
```

Run `claude` once in a terminal and sign in. On Windows use the native `claude.exe`, not the npm package. If
`ANTHROPIC_API_KEY` is set, check that the key is valid. Then answer the item (see "An item was escalated").

### A usage limit

```text
Claude Code hit a usage or rate limit; wait until it resets, then answer the item to run it again
```

Paja doesn't retry a limit as a new session, since it would fail the same way. Wait until the limit resets, then queue
the item again with `paja work answer <number> "<anything, for example: continue>"`.

### The hook self-test failed

```text
the deny-list hook command `<command>` failed its self-test (it must block `git push` and allow `git status`), so no
agent will start; rebuild paja from main, and check that every path in the command exists as written
```

Before each agent, Mestari checks that the deny-list hook blocks `git push` (`git commit` for a read-only agent)
and allows `git status`. Install the newer release, or run `cargo install --path crates/paja` again from an
up-to-date checkout of `main`, and make sure nothing moved or deleted the hook's copy of the binary in `$PAJA_HOME/hook`. If Claude Code never called the hook, the message begins
`Claude Code never called Paja's deny-list hook during the agent's run`; look for settings that disable hooks, such as
`disableAllHooks` in managed settings.

### An agent reported a problem with its environment

```text
Paja: <owner/name>#<number> reported a problem with its environment
```

```text
agents keep reporting the same problem with their environment: 2 runs reported "<report>"
```

An agent of the run found something it needed broken or missing (a program, a file, a permission, a check) and
reported it; the run went on as it would have. `paja work record <number>` shows each report under the step that made
it, and Paja Desk marks the item's card. Fix what the report names (install the program, add it to `.paja/commands`,
fix the check), since otherwise every run pays for it. A report of `Paja's deny-list hook refused <n> commands` is
Mestari's own: the agent kept trying commands the hook doesn't allow. The report is the agent's words and may be
wrong; Paja never acts on it.

### An unattended run has no sandbox

```text
this run is unattended (it doesn't ask you before it starts) and has no sandbox, as there is no `sbx` on PATH, so its
agents and the code they write would run directly on this computer, as you, with your files and sign-ins; install
Docker Sandboxes (`sbx`) so runs are sandboxed, or let unattended runs start without a sandbox with `paja settings set
unattended-host allow` (in Paja Desk: Settings, "Unattended runs without a sandbox")
```

`paja run --every`, `--workers`, `--yes`, `--stop-on-stdin`, a run without a terminal and every run Paja Desk starts
ask nobody before they start. Without a sandbox they stop here, before anything is claimed; a loop or a factory ends
instead of trying again. Two ways out:

- Install [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) (`sbx`), so agents and checks run in a sandbox (see
  [`safety.md`](./safety.md)). When the error says `PAJA_SBX is off`, unset `PAJA_SBX` too: `off` keeps runs on your
  machine even with `sbx` installed.
- Or let unattended runs start without a sandbox: `paja settings set unattended-host allow` (in Paja Desk: Settings,
  "Unattended runs without a sandbox"). Agents and the code they write then run directly on your computer, as you, with
  your files and sign-ins, without asking. `paja settings reset unattended-host` takes it back.

A single `paja run` on a terminal still asks "Go ahead?" and starts when you answer yes. `paja run --check` says which
it will be.

### Paja isn't set up for this repository yet

```text
Paja isn't set up for this repository yet: .paja/checks isn't on main; run `paja run` (or press Start in Paja Desk), which sets it up first, or `paja init`
```

The default branch has no `.paja/checks`, so `paja init` never ran there or its pull request was never merged. Press
**Start** in Paja Desk or run `paja run`: the run opens Paja's setup pull request, merges it once its CI passes and
goes on (see [setup.md](./setup.md#setting-up-your-own-repository)). If the setup stops (failed CI, no CI report, a
pull request that changes more than the setup writes, a refused merge), its error names the pull request; fix what it
says and start again, which takes that pull request up where it is.

```text
.paja/checks on main has no commands; add the check commands there
```

Vasara's checks are read from the default branch, never from the branch under review. Put one command per line in
`.paja/checks` there (the commands Paja must run before a change may land), and merge it.

### The repository has no CI

```text
this repository has no active GitHub Actions workflow, so Paja would wait for CI that never comes; add a workflow that runs the
checks on pull requests, or put `none` in .paja/ci on the default branch to land on Vasara's checks and the reviewers
alone
```

Pick one of the two fixes named in the message. See "CI" in [`setup.md`](./setup.md). If a workflow exists but no check
shows up on the pull request, Paja waits up to 30 minutes for one, since GitHub is sometimes that slow to start a
workflow, and waits again from the back of the queue to land. After the third wait it stops with `Paja waited for CI
3 times. The last wait: no CI checks appeared on <pr> within 30 minutes, so Paja did not land it`. Look at the
pull request first: if its checks have run since, answer the item and Paja checks its CI again before it lands. If they
never start, make the workflow run on `pull_request`. With a `wait` shorter than 30 minutes in `.paja/ci`, the message
names that instead.

### CI still going at the limit

```text
Paja waited for CI 3 times. The last wait: CI on <pr> was still going after 120 minutes, so Paja stopped waiting for it
and did not land it
```

Paja waits for CI three times, each from the back of the queue to land, before the item is escalated with the checks as
they stood. A hung CI can hold its item for three times the `wait`. Look at the pull request's checks on GitHub: a job
may be stuck, or queued with no runner to take it. Once it is unstuck, answer the item, and Paja checks the pull
request's CI again before it lands. If the repository's CI simply takes longer, put `wait <minutes>` (up to 1440) in
`.paja/ci` on the default branch. See "CI" in [`setup.md`](./setup.md).

### The tamper stop

```text
Paja stopped on <repository> because git's configuration changed during a run (<what changed>); it runs no git or gh
there until a person has checked and restored those files and runs `paja tamper-checked --repo <a
checkout of it>` (or `paja run --tamper-checked`)
```

Something an agent or a check ran changed git's configuration in the repository, which could make later git commands run
code. Paja stops and runs no git or gh in that repository, not even to clean up. Look at the files the message names
(`.git/config`, hooks and the like), restore them, and then run `paja tamper-checked`, which clears the stop without
starting a run (`paja run --tamper-checked` clears it and runs). When no stop held the repository it says so and changes
nothing (`was_locked: false` with `--json`).

### The sandbox's disk is full

```text
No space left on device
```

in a check's output means the sandbox's disk filled up, not that the change is wrong. Every item's run shares one
sandbox, and each worktree has a build directory there (`~/.cache/paja-target/<worktree>-<hash>`) of up to a few
gigabytes, with its tests' temporary folder (`.paja-tmp`) inside it. Paja keeps the disk clear on its own:

- When an item's environment is removed (it landed, was parked or ended, or a sync freed it because its parked item's
  issue was closed), its build directory and temporary folder are removed at once. Another worktree's are never
  touched.
- When a check command or an agent's session ends, however it ended, the processes it started that still run in the
  sandbox (a `paja run --every` a stopped test left behind, say) are ended. Another step's are never touched.
- Whenever Paja starts the sandbox, it removes the build directories of worktrees that are gone and that nothing used
  for an hour: what a run that was stopped left behind.
- A factory admits another item only when the disk has room for one more build (4 GB), counting 4 GB as taken for
  each item started in the last 15 minutes, whose build may not show yet. Until then the item waits, and
  `paja factory status` and Desk say it `waits for disk space`, with the free and the needed space. A factory with
  nothing running still admits one, after a prune, so it never stands still.
- When a check fails on a full disk (its output says so, or less than 512 MB is free), the run doesn't send it to the
  builder and uses up no round: Paja removes what is safe to remove (build directories of gone worktrees and test
  folders in `/tmp`, in both of which nothing changed for an hour) and runs the checks again on the same commit. If the
  disk is still full, the run waits for space, up to 30 minutes, and runs them again once there is room. A failure
  that still says the disk is full when it has room for a build (4 GB) is the change's, and goes to the builder.

After those 30 minutes the item is parked with a question that names the sandbox's largest directories, and you get one
notice. Free space, then answer it (`paja work answer <number> "freed"`), and the run goes on. To
see what takes the room: `sbx exec <name> sh -c 'du -sh ~/.cache/paja-target/* /tmp/* 2>/dev/null | sort -h | tail'`
(the sandbox is `paja` unless `PAJA_SBX_NAME` names another). Remove only what no running item needs: a build directory
whose `.paja-dir` names a worktree that no longer exists is safe to remove; so are old folders in `/tmp`.

### An item was escalated

```text
#<number> escalated:
Paja tried 5 rounds and the change still isn't ready. Last feedback:

<the reviewers' feedback>

Answer with what should change, or what is out of scope.
  answer: paja work answer <number> "<your answer>"
```

Five rounds is the most Paja spends on one change. Read the feedback, then answer with `paja work answer <number>
"<your answer>"` (or `/paja:answer` in Claude Code). The answer is posted on the issue, the item is queued again and its
next run gets the answer.

### The Windows home folder is on a drive without permissions

```text
<PAJA_HOME or the hook folder> <why>, so another account could change what's in it; delete it and Paja recreates it for
this user only (on a drive without permissions, such as FAT32 or exFAT, set PAJA_HOME to a folder on an NTFS drive
instead)
```

Paja keeps the deny-list hook's binary in its home, and no other account may be able to write there. Delete the folder
the message names so Paja recreates it for you alone, or set `PAJA_HOME` to a folder on an NTFS drive.

## Updating

From a release: download the new release and replace the `paja` binary. From source: pull `main` and run
`cargo install --path crates/paja` again. Then update the plugin with `claude plugin update paja`. Nothing else needs
doing: the event log (`$PAJA_HOME/events.jsonl`) carries over, and a newer Paja reads older logs.

## Uninstalling

1. Stop any running `paja run`. Press Ctrl+C.
2. Remove the worktrees Paja made (see below) while the binary is still installed.
3. Remove the binary: `cargo uninstall paja` if you installed from source, or delete the downloaded file.
4. Remove Paja Desk by uninstalling the app, called **Paja** (Paja Desk up to 0.6.0), the way your system uninstalls
   apps.
5. Remove the plugin: `claude plugin uninstall paja`.
6. Delete `$PAJA_HOME` (`.paja` in your user profile unless you set it). It holds the event log, the hook's copy of the
   binary and the environments under `envs/`. **Deleting it loses the history**: what was queued, landed or escalated,
   and what each step spent. Keep `events.jsonl` if you may want that history later.

### Worktrees Paja left behind

Each environment is a git worktree under `$PAJA_HOME/envs/<name>`, on a branch `paja/<name>`. An interrupted run leaves
its worktree for the next run to resume. To clean up:

```sh
paja env list
paja env remove <name>
```

`paja env remove` removes the worktree and keeps its branch (delete the branch with `git branch -D paja/<name>` if you
don't want it). It refuses a worktree with uncommitted changes; `paja env remove <name> --force` discards them.
