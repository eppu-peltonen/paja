# Running Paja safely on your machine

Read this before your first `paja run` on a computer that holds anything you care about. Setup is in
[`setup.md`](./setup.md); the full design is in [`design/architecture.md`](./design/architecture.md).

## What the agents can and can't do

Every agent Paja starts (builder and reviewers) runs under these limits. Claude Code's auto mode is the base layer: its
safety improvements arrive with Claude Code updates, so keep Claude Code current. On your machine the deny-list hook
adds to it; in the sandbox the hook does not run, and the sandbox and auto mode are the guard.

- **The deny-list hook (on your machine).** A thin extra layer for what only Paja knows (no `git push`, the programs in
  `.paja/commands`, fail closed); it is not a sandbox and does not replace auto mode. Each tool call goes to `paja
  hook`, which allows the file tools, local `git` and the programs in `.paja/commands` (`cargo` when the file is
  missing), in plain shapes, and blocks the rest. It fails closed. Reviewers run it read-only. No settings file or MCP
  server loads, so neither your settings nor a file on the branch can loosen it.
- **Protected files (on your machine).** The hook refuses an agent's write to a file or directory whose name
  `.paja/protected` on the default branch lists, at any depth and in any letter case: the files that only configure a
  linter, formatter, type checker or test runner, so a builder can't loosen the checks that judge it. `.git`, `.github`,
  `.claude` and `.gitattributes` are always protected; without the file the list is Rust's (`.cargo`,
  `rust-toolchain`, `rustfmt.toml`, `clippy.toml` and their variants). The agent is told the file and that the rule
  comes from `.paja/protected`. `paja init` fills the list for the stacks it knows, and every name in it belongs in
  `.paja/high-risk` too (`paja run --check` warns otherwise): in the sandbox the hook doesn't run, and the two
  reviewers of a high-risk change are the guard. A file that also holds what a change may need, such as a package
  manifest, is only high risk.
- **`--tools`.** An agent is given only the built-in tools its role needs. There are no web or subagent tools.
- **Auto mode.** Claude Code always starts with `--permission-mode auto`, never a weaker mode. A Claude Code that rejects
  it stops the step with an error telling you to update it.
- **Turn caps.** Each session has `--max-turns` (80 for builders, 30 for reviewers, set per role in `.paja/models`), so
  an agent going in circles can't burn your usage.
- **Checks come from the default branch.** The standard (`.paja/checks`, `.paja/commands` and the rest, or the same
  files in `.leima/` when the repository keeps them there), `.paja/models` and the rest of `.paja/` are read from
  `main`, never from the branch under review, so a change can't edit the checks that judge it.
- **Review before landing.** A reviewer that didn't write the change must approve it, and CI must be green (high-risk
  changes need two reviewers).
- **You approve changes to the safety boundary.** A change that touches a path `.paja/boundary` on the default branch
  lists (in Paja, whose list is `.leima/boundary`: the hook, the sandbox, how agents start, `.leima/checks`,
  `.leima/commands`, `.leima/high-risk`, `.leima/boundary` and `.github/`) doesn't land on its reviewers' approval alone. With CI green and before the merge,
  the run asks you (reason `boundary`, never the arbiter), naming the files, the commit and the pull request. Read the
  pull request, then `paja work answer N approve` lands that commit on the next run, as long as nothing was added to
  the branch since; any other answer sends it back to the builder with your words. Every boundary path must be high
  risk too, which `paja run --check` checks.

**Without a sandbox, code an agent writes runs as you when the checks run.** The hook is a guardrail, not a sandbox.
Tests and build scripts on the branch run as your user, with your files and your sign-ins (for example credential files
in your home folder). Paja detects changes to git's configuration and hooks and stops (see below), but it cannot see
everything such code does. `paja run --check` warns while there is no sandbox, and `paja run` says so before it starts.
On Linux, `bwrap` closes this for the checks without Docker (see below).

### The hook's two modes

Portti, the deny-list hook (`leima hook`, which `paja hook` runs), has two modes.

- **Sealed**, in every session Mestari starts: Mestari passes the worktree, the factory's home and the allowed programs
  (`--root`, `--home`, `--programs`). The agent changes files only in its worktree, runs local git and the listed
  programs, and never pushes or calls `gh`, since Mestari does those itself.
- **Open**, in a Claude Code session you start yourself with `leima hook` registered (`docs/setup.md` has the
  settings): no arguments. The root is the git worktree the session works in; the programs and protected names are
  the builder's from the standard on the default branch. A session checked out on the very branch the standard is read
  from (the local `main` of a repository with no `origin/main`) gets no bounds and every call is refused, since its own
  commits would change its rules: start it on a branch of its own. Reads and writes are judged as in sealed mode. Besides that
  the session may push the branch checked out to its own name on `origin` (`git push origin <branch>`, with no flags
  but `-u`/`--set-upstream`, `-q`/`--quiet` and `-v`/`--verbose`), and run `gh pr create`, `gh pr view`, `gh pr checks`, `gh issue view` and `gh issue list` with the
  flags each lists (no `--repo`, no `--body-file`, no `--web`; and no `--jq`/`-q` or `--template` on the read
  commands, since `gh` evaluates them with access to the environment, so a session could read the credentials in it;
  it filters the `--json` output with a program the commands file allows instead), and `leima land`, `check`, `status` and `review`. It
  may not push the default branch or any other branch, force a push or delete a branch, run `gh pr merge`, `gh api` or
  any other `gh` command, run `leima approve`, write anything under the git directory, or start `claude`, `codex` or
  `paja`, whatever the commands file lists. A commands file that lists `gh` or `leima` is an error, since the hook
  judges them by its own rules.

In both modes the hook notes, for each call it allows that writes a file or makes a commit, one line in
`leima/sessions/<session id>` in the git directory all worktrees share (`git rev-parse --git-common-dir`); in sealed
mode a subagent's call is noted under the session id it carries, with its agent id. Reads are not noted. Open mode
refuses a call with no session id, and refuses a subagent's writes and commits (a call with an `agent_id`): that a
subagent's calls carry the session's own id is not confirmed, and if they didn't, its writes would escape the notes.
A subagent there reads and runs commands; the main session makes the change. The notes are evidence, not a boundary: a command the hook allows (a build script,
`cargo fmt`) can write files in ways the hook can't see, so the harness's sandbox and the review of the diff stand
behind them. A commit is noted with the commit it was made on, and a `leima review` the hook allows is noted too and
left a ticket for its own worktree, so the verdict names its session (a `leima review` that earned no ticket, such as
a subagent's call in the same worktree within the minute, can still take that worktree's ticket); a review counts only from a session that wrote and committed nothing
(`docs/design/landing.md`, When a review counts in Leima). That proves sessions were apart, not that the review was
good: a harness that lets one session drive another could still coordinate them, and a session you fork from the
builder's has a new id and looks clean.

What the hook can't see: it judges a command's text, not what the program it starts does, so what a test or build
script does is the sandbox's to confine. A session forked or cleared by you (`/clear`, `/branch`, `--fork-session`)
starts a new session id, so its notes start empty; `--resume` and `--continue` keep the id. Open mode keeps what it
needs of the standard in the git directory by the default branch's commit (`leima/standard/<commit>`), so code that can
write the git directory, such as a test the session runs without a sandbox, could change what the next call is
allowed.

**A run nobody confirms needs a sandbox, unless you allowed it.** A single `paja run` on a terminal shows a summary with
a "no sandbox" line and asks "Go ahead?"; your answer is your decision for that run. A run that asks nobody (`paja run
--every`, `--workers`, `--yes`, `--stop-on-stdin` or one without a terminal) refuses to start on your machine, before it
claims anything, and its error names both ways out: install Docker Sandboxes (`sbx`), or allow it with `paja settings
set unattended-host allow`. `PAJA_SBX=off` alone doesn't allow it; the
setting does, and the event log records when you set it. A factory decides once, for its workers and its daily triage.
Each `run.started` of a run nobody confirmed records `unattended: true`.

## The sandbox

When [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) (`sbx`) is installed, `paja run` (and `paja run
--workers`, `paja triage` and `paja init`'s agents) runs every agent and every check inside a sandbox of the
repository's own, named `paja-<folder>-<hash>` (`sbx ls` lists them). A sandbox named `paja`, from before sandboxes
were per repository, is still used for the repository it was made for.
You don't set anything: Paja finds `sbx` on your `PATH`. Nothing requires Docker either; without `sbx`, agents and
checks run on your machine as described above, and a run nobody confirms starts only once you allowed it.

1. Install Docker Sandboxes (`sbx`). Before a run uses it, Paja checks that `sbx version` and `sbx ls` work (`sbx ls`
   needs the Docker engine), for at most about 10 seconds. If they don't, `paja run` stops with an error that says to
   start Docker Desktop. It never falls back to running on your machine, then or later in the run.
2. Sign in to Claude Code with `sbx secret set anthropic`, which every sandbox uses, or once inside a sandbox:
   `sbx exec -it <sandbox> claude`, then `/login`. (The first run creates the sandbox; a run whose agent finds it isn't
   signed in parks the item with this command in the question.)
3. If the project's checks need tools, put a POSIX shell script in `.paja/setup` on the default branch. Paja runs it in
   the sandbox once, and again when it changes. It runs as the sandbox's ordinary user: install under `~/.local` and
   link the programs into `~/.local/bin`, which is on `PATH` for every command there. A project `paja init --new` or
   Make project generated has one already, written for its stack.

The sandbox's network follows `sbx`'s own policy (`sbx policy ls`), which lets through package registries, code hosts
and official download hosts but names some registries without their subdomains. So that .NET, Java, Ruby and Elixir
projects can restore and install there, every start of the sandbox Paja runs in (its own, or the one `PAJA_SBX_NAME`
names) allows, for that sandbox only, the hosts that list leaves out: `api.nuget.org` and `globalcdn.nuget.org` (NuGet),
`builds.dotnet.microsoft.com` and `ci.dot.net` (the .NET SDK), `repo1.maven.org` (Maven Central), `api.adoptium.net`
(Java), `index.rubygems.org` (RubyGems), and `repo.hex.pm` and `builds.hex.pm` (Hex), with `sbx policy allow network
--sandbox <name> ...`. `sbx` adds nothing for a host already allowed, applies the rule to a running sandbox at once and
removes it with the sandbox; `sbx policy ls <name>` shows it. Other sandboxes on the machine are not changed. If adding
the rule fails, Paja says so and goes on; the next start tries again.

`PAJA_SBX` overrides the choice. `PAJA_SBX=off` (or an empty value) always runs on your machine, without asking `sbx`
anything. `PAJA_SBX=<program>` names the `sbx` program to use, as a path or a name on `PATH`; then a sandbox that can't
start stops the run in the same way. On Windows, PowerShell: `$env:PAJA_SBX = "off"`.

`paja run --check` and the first progress line of `paja run` say which way agents run and why: `sbx` found on `PATH`,
`PAJA_SBX` set, `PAJA_SBX` off, `bwrap` (below), or no `sbx` found. Each `run.started` event in the log records it too,
as `backend` (`sandbox`, `native` or `host`) and `backend_why` (`detected`, `set`, `bwrap`, `off`, `not_found` or
`bwrap_failed`).

What it adds: code only reaches the worktrees and the repository's `.git` directory. Your home folder, credential files,
global git configuration, Paja's event log and the hook's binary are not in it, and neither are your environment
variables. If a run says the sandbox lacks a directory, remove the sandbox it names with `sbx rm <sandbox>`; the next run makes
it again.

### Linux without Docker: the checks under `bwrap`

On Linux, when there is no `sbx` and [bubblewrap](https://github.com/containers/bubblewrap) (`bwrap`) is on your `PATH`,
Vasara's checks (the branch's tests and build scripts) run under `bwrap`, which the kernel enforces with no Docker and no
daemon. A check sees the system (`/usr`, `/bin`, `/lib*`, `/etc`) and the toolchain (cargo's and rustup's sources and
toolchains, and the folders of the programs in `.paja/commands`) read-only, its worktree and the repository's `.git`
directory writable, and an empty home and `/tmp` that are gone when it ends. Nothing else of your home folder, none of
Paja's home, and none of your environment variables but the few that say where things are. The network stays on, since
checks fetch dependencies; with nothing of yours to read, there is little to send. Paja doesn't install `bwrap`:
`apt install bubblewrap`, `dnf install bubblewrap` or your distribution's package.

What it does not cover: **the agents still run as you**, under the deny-list hook, since Claude Code needs your
sign-in; so the hook still guards them, and a run nobody confirms still needs `paja settings set unattended-host allow`.
The agents' own shell commands run in Claude Code's sandbox (below), the checks' network is not filtered, and
`.paja/setup` doesn't run (the checks use your tools).
A check that needs something outside those folders (a database socket, a tool installed somewhere else) fails there;
`paja run --check` names a check command whose program it can't reach.

Before a run uses it, Paja checks that `bwrap` can start a confined `true` (within about 10 seconds). If it can't (some
distributions restrict the unprivileged user namespaces `bwrap` needs, and the message says so), the run goes on your
machine as above and says why. Once a run has used it, a `bwrap` that stops working stops the run; the checks never
fall back to your machine partway. `PAJA_BWRAP=off` never uses it; `PAJA_BWRAP=<program>` names the one to use.

### Without Docker: the agents' commands in Claude Code's sandbox

Without `sbx`, on Linux and macOS, each agent's shell commands (its `cargo test`, its scripts) run in Claude Code's own
sandbox: Mestari passes it on, with no fallback outside it (`failIfUnavailable`, `allowUnsandboxedCommands: false`),
every command still through the deny-list hook (`autoAllowBashIfSandboxed: false`), no network, and the token variables
Paja strips (`GH_TOKEN`, `GITHUB_TOKEN`, `GH_ENTERPRISE_TOKEN`, `GITHUB_ENTERPRISE_TOKEN`, `CARGO_REGISTRY_TOKEN`) hidden
again. Mestari gives these as `sandbox.enabled`, `failIfUnavailable`, `allowUnsandboxedCommands`,
`autoAllowBashIfSandboxed`, `credentials.envVars` (each `mode: "deny"`), `network.allowedDomains` with
`network.strictAllowlist`, and `filesystem.denyRead`, `filesystem.allowRead` and `filesystem.allowWrite`, in the
`--settings` of a session that loads no settings files (Claude Code 2.1.332 honours them there). A command can write
only its worktree, the repository's `.git` directory (commits need it), its throwaway `PAJA_HOME` and the temporary
folder Claude Code names in its `TMPDIR`; `/tmp` itself is read-only to it. Paja finds that `.git` directory once, from
the repository, when the run starts, and holds it for the whole run, so a command can't widen what the next session
may write by changing a worktree's `.git` file; as with `bwrap`, a run whose `.git` directory is, or holds, your home
folder or Paja's home stops and says to move the repository. Your home folder is unreadable to it
except its worktree, that `.git` directory and the toolchain: `~/.cargo/bin`, `~/.cargo/registry`, `~/.cargo/git` and
`~/.rustup` (or where `CARGO_HOME` and `RUSTUP_HOME` say), all read-only; so `~/.cargo/config.toml` and
`~/.cargo/credentials.toml` stay out. Nothing of the toolchain needs to be writable: with its sources already
downloaded, cargo builds and tests with its home read-only, without the `.package-cache` lock it can't create there.
A build that has to download a dependency fails, as it has no network: build once outside the run first. On Linux it
needs `bwrap` and `socat` on `PATH`; macOS has its sandbox built in. The run's summary says "agent commands:
sandboxed", and `run.started` records `agent_sandbox: true`.

Before the first agent of a run, Paja tests it with a short Claude Code session whose working folder sits in your home
folder, as the agents' worktrees do: a command there must be able to write that folder, and must fail to write a file
beside it and fail to read a canary Paja puts beside it. A missing program, a Claude Code
that won't start with these settings, or a command that gets out stops the step before any agent starts, and the error
says what to install or update. `paja run --check` runs the same test ("agent sandbox") and names a missing program.
On Linux `PAJA_BWRAP=off` leaves the agents' commands unconfined, as it does the checks.

What it does not cover: Claude Code's file tools (Read, Edit, Write) and the hooks run outside it, as you, under the
deny-list hook; Anthropic describes this sandbox as lowering risk, not as a security boundary. So a run nobody confirms
still needs `paja settings set unattended-host allow`. Native Windows has no such sandbox: there the agents' commands
run as you, and Docker Sandboxes is the answer. In Docker Sandboxes the sandbox itself confines everything, and Claude
Code's sandbox is not used.

| Backend and platform | Agents' shell commands | Vasara's checks | Agents' file tools |
| --- | --- | --- | --- |
| `sbx`, any platform | Docker Sandboxes | Docker Sandboxes | Docker Sandboxes |
| `native` (Linux) | Claude Code's sandbox | `bwrap` | you, under the deny-list hook |
| `host`, Linux or macOS | Claude Code's sandbox | you | you, under the deny-list hook |
| `host`, Windows | you, under the deny-list hook | you | you, under the deny-list hook |

## A GitHub token for Paja only

`gh` signs in as you, with all your repositories. Give Paja a narrower one instead:

1. On GitHub, go to Settings, Developer settings, Personal access tokens, Fine-grained tokens, and generate one.
2. Under Repository access choose **Only select repositories**, and pick the one repository.
3. Repository permissions: **Contents**, **Pull requests** and **Issues** read and write; **Workflows** read. Leave the
   rest at no access. Pick a short expiry.
4. In the shell that runs `paja run`, set `GH_TOKEN`; `gh` uses it over its stored sign-in, in that shell only:

```sh
export GH_TOKEN=<the token>
paja run --every 5
```

In PowerShell: `$env:GH_TOKEN = "<the token>"`. Your other terminals keep your own sign-in. Check with `gh auth status`
and `paja run --check`. Paja needs the token to merge pull requests, so the repository's settings must let it; if you
protect the default branch, a token cannot get around that. Don't write the token in a file in the repository.

The token must be a user account's, with write access to the repository: a factory's claims count only then (see
[Whose claims count](#whose-claims-count)), so a GitHub App's installation token can't claim work.

## Whose issues are work

An issue with the work label (or the follow-up label) is built only when its author can write to the repository. Its
author can edit the text after you label it, so the label alone doesn't make an outside account's issue safe to build
from. Paja skips such an issue, lists it under `not_trusted` in `paja work sync --json` and tells you once. If you want
what it asks for, run `paja work draft --from <number>`: the issue's text is read as data, and only the spec you file
becomes work. A run checks the author and the text again before it builds and before it lands. A permission lookup
that fails counts as a no. For a private repository whose every reader you trust, `authors = anyone` in `.paja/queue`
on the default branch turns the check off.

## Whose claims count

Factories that share a queue claim an item with a `Claimed by` comment on its issue. On a public repository anyone can
comment, so a claim counts only when its author can write to the repository (admin, maintain or write permission, as
GitHub answers it for the token in use); any other claim comment holds nothing, and `paja work sync --json` lists the
ones it read under `claims_ignored`, so you can see when someone posts them. Paja doesn't delete or hide them: do that
on GitHub, and block the account if it keeps on.

A permission lookup that fails, for a brief GitHub API error say, counts as a no, so it can lead to duplicate work:
another factory's live claim doesn't count for that read, and a factory racing for the item then can win it and build it
too. A factory renewing or freeing its own claim still counts the claim its own account wrote.

## Protect the default branch and the release tags

Everything Paja trusts comes from the default branch: the checks Vasara runs, the programs agents may run and the list
of high-risk paths that calls for two reviewers. Every change is meant to reach it through the build, check and review
loop. But any account or process holding a token that can write the repository (yours, Paja's, a CI job's) could push
straight to it, or move a release tag to another commit, and one command that escapes on the host would then go
around the whole loop and change what the next run trusts. GitHub's branch and tag rules close that door: with a pull
request and a status check required, force pushes and deletion blocked, and release tags locked, the only way in is
the one Paja reviews. Required approvals stay at zero, since agents review and no person would be there to approve.
[`setup.md`](./setup.md#protect-the-default-branch-and-the-release-tags) lists the rules; `paja run --check` warns
while they are missing.

Where GitHub can't protect the branch (a private repository on a free plan has no branch rules), `leima land` is the
gate that still holds against agents: in a session, the hook allows `leima land` and refuses every other way to merge
(`gh pr merge`, `gh api`, a push to the default branch, a forced push or a deleted branch), so a session finishes its
own work only when the head commit has what the standard requires. It does not hold against you: you can always merge
by hand, and that is intended. Without branch rules a token that can write the repository can still push straight to
it from outside a session, so keep such tokens off the machines agents run on.

## Stopping and undoing

- **Stop a run:** Ctrl-C. The first lets the step in flight finish and then stops; the item stays active and the next
  `paja run` resumes it. A second Ctrl-C ends the agent or check at once.
- **The tamper stop.** If an agent or a check changed git's configuration or hooks in the repository, Paja records
  `run.tampered`, runs no git or gh there and every later command on that repository refuses. The error names the files
  that changed. Look at them, restore them (`.git/config`, hooks and the like), then clear the stop:

  ```sh
  paja tamper-checked
  ```

  (`paja run --tamper-checked` clears it and starts a run.)

  See [`troubleshooting.md`](./troubleshooting.md).
- **Undo a landed change.** Each change lands as one squashed pull request. Open the merged pull request on GitHub and
  press **Revert**, which opens a new pull request that undoes it. Or, in a clone, `git revert <commit>` the change's
  commit on the default branch and push it through a pull request. Paja never rewrites history.

## What Paja sends where

- **To Claude, through Claude Code:** the issue's text, the code in the worktree, tool output and the diffs reviewers
  read. Paja has no other model connection; your Claude Code account's terms apply.
- **To GitHub, through `gh`:** the branch, pull requests, comments, review results, escalation questions and follow-up
  issues. **In a public repository all of these are public.** Don't put secrets in issues, and don't point Paja at a
  private repository you wouldn't want its text copied from.
- **To a notification URL,** only if you set `PAJA_NOTIFY`: the repository and the issue's number and title.

Paja's own state (the event log) stays in `PAJA_HOME` on your machine.
