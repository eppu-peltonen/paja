# Setting up Paja

How to install Paja and start it on its own queue. Paja runs natively on Windows and Linux. Before the first run, read
[`safety.md`](./safety.md): what the agents can do on your machine, the sandbox and a GitHub token limited to one
repository.

## What Paja needs

- **Git.** On Windows, Git for Windows, whose shell runs Vasara's checks.
- **The GitHub CLI** (`gh`), signed in to an account that can push to the repository and merge its pull requests.
- **Claude Code**, signed in. On Windows use the native `claude.exe` from the installer below, not the npm package.
- **Paja itself:** a prebuilt `paja` from a GitHub release, or built from source with Rust.

## Install a release

Each release on <https://github.com/eppu-peltonen/paja/releases> has a `paja` archive per platform and a
`SHA256SUMS` file: `x86_64-pc-windows-msvc` (`.zip`) and `x86_64-unknown-linux-gnu` (`.tar.gz`). There are no macOS
builds. Each archive holds `paja` (`paja.exe` on Windows), the license, the README and the changelog.

On Windows, in PowerShell, install the other tools, then put `paja.exe` in a folder on your `PATH`:

```powershell
winget install Git.Git GitHub.cli
irm https://claude.ai/install.ps1 | iex
$v = (irm https://api.github.com/repos/eppu-peltonen/paja/releases/latest).tag_name
$name = "paja-$($v.TrimStart('v'))-x86_64-pc-windows-msvc"
$dir = Join-Path $env:LOCALAPPDATA "Programs\paja"
irm "https://github.com/eppu-peltonen/paja/releases/download/$v/$name.zip" -OutFile "$env:TEMP\$name.zip"
irm "https://github.com/eppu-peltonen/paja/releases/download/$v/SHA256SUMS" -OutFile "$env:TEMP\SHA256SUMS"
$want = ((Get-Content "$env:TEMP\SHA256SUMS" | Where-Object { $_ -like "* $name.zip" }) -split '\s+')[0]
$got = (Get-FileHash "$env:TEMP\$name.zip" -Algorithm SHA256).Hash
if ($want -and $got -eq $want) {
  Expand-Archive "$env:TEMP\$name.zip" $env:TEMP -Force
  New-Item -ItemType Directory $dir -Force | Out-Null
  Copy-Item "$env:TEMP\$name\paja.exe" $dir
  $path = [Environment]::GetEnvironmentVariable("Path", "User")
  if (($path -split ';') -notcontains $dir) { [Environment]::SetEnvironmentVariable("Path", "$path;$dir", "User") }
} else { Write-Error "$name.zip doesn't match SHA256SUMS; download it again, and don't install it" }
```

The `if` block installs `paja.exe` only when the archive's checksum matches the release's `SHA256SUMS`, and adds its
folder to your `PATH` only once, so an update can run the same lines.

On Linux, install Git, the GitHub CLI and Claude Code, then:

```sh
v=$(curl -fsSL https://api.github.com/repos/eppu-peltonen/paja/releases/latest | sed -n 's/.*"tag_name": *"\(.*\)".*/\1/p')
name="paja-${v#v}-x86_64-unknown-linux-gnu"
curl -fsSLO "https://github.com/eppu-peltonen/paja/releases/download/$v/$name.tar.gz"
curl -fsSLO "https://github.com/eppu-peltonen/paja/releases/download/$v/SHA256SUMS"
grep " $name.tar.gz\$" SHA256SUMS | sha256sum -c - \
  && tar -xzf "$name.tar.gz" && mkdir -p ~/.local/bin && cp "$name/paja" ~/.local/bin/
```

The last command installs `paja` only when its checksum matches.

`~/.local/bin` must be on your `PATH`. Open a new terminal (on Windows, a new PowerShell window), sign in with
`gh auth login` and `claude`, and check with `paja --version`, which names the version and the commit it was built
from. To update, install the newer release the same way.

## Build from source

Contributors, and anyone who wants Paja's latest `main`, build it with Rust, through rustup. On Windows, Rust also
needs Microsoft's C++ build tools, which provide the linker (`link.exe`).

### Windows

In PowerShell:

```powershell
winget install Git.Git GitHub.cli Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
irm https://claude.ai/install.ps1 | iex
```

The build tools are needed even when rustup doesn't ask for them. Without them `cargo install` fails with
``linker `link.exe` not found``. Their install takes several minutes.

Then open a **new** PowerShell window, so the new tools are on `PATH`, and run:

```powershell
gh auth login
claude          # sign in, then exit
git clone https://github.com/eppu-peltonen/paja C:\Projektit\paja
cd C:\Projektit\paja
cargo install --path crates/paja
paja run --once
```

`paja run --once` takes one item, shows what it will do, and exits when the item has landed or been escalated. When
you are comfortable with that, `paja run --every 5` keeps going.

The clone can go anywhere. Keep Paja's home in its default place (`.paja` in your user profile): Paja keeps the
deny-list hook's binary there, and other accounts must not be able to write to it. A drive without permissions, such
as FAT32 or exFAT, won't work.

### Linux

Install Git, rustup (<https://rustup.rs>), the GitHub CLI and Claude Code, sign in to `gh` and `claude`, then:

```sh
git clone https://github.com/eppu-peltonen/paja ~/paja && cd ~/paja
cargo install --path crates/paja
paja run --once
```

Then `paja run --every 5` keeps going, as described below.

## Setting up your own repository

In a checkout of an existing repository, with `gh` signed in and the default branch pushed:

```sh
paja init          # --ci also writes a GitHub Actions workflow when the repository has none
```

Or just start: `paja run` (and **Start** in Paja Desk) on a repository whose default branch has no `.paja/checks` sets
it up first. It opens the same pull request `paja init` opens (or takes up the one an earlier start left open from this
repository's `paja/init`, never a fork's), waits for its CI as a run waits for a change's when the repository or the
pull request has workflows (at most an hour; no check at all within 30 minutes stops it too), and merges it at the
commit whose CI passed, then goes on to the run. Starting is your go-ahead for the setup, so nobody reviews that pull
request: it is merged only while it changes nothing but what the setup writes (`.paja/`, `CLAUDE.md`,
`.github/workflows/paja.yml`), on a terminal `paja run` asks first, and a run nobody confirms sets up only where its
agents may run (a sandbox, or the `unattended-host` setting) and not while a usage window is used up. Only the commit
this checkout's setup pushed is merged, and never one whose `.paja/checks` has no command (when Paja knows no check for
the repository, fill them in on `paja/init` and push it). Before it waits, it writes the checks it sets and the programs
it lets agents run on stderr. It opens the pull request into the repository's default branch only: when this
checkout's `origin/HEAD` names another branch, it stops and says to run `git remote set-head origin --auto`. Stopping
the run while the init agent works stops the setup before it pushes anything. When CI fails or doesn't report, the pull
request holds other changes, or the merge is refused, the run stops with what to do (a Start that kept running stops
too), leaves the pull request open and, when nobody confirmed it, sends a notice; fix it and start again. A factory's
workers never set up: the factory did.
`paja run --check` says "Paja isn't set up for this repository yet" as a warning, not a failure, and leaves out the
checks the setup takes care of (the work label, `.paja/checks`, CI).

### Detection

`paja init` runs one agent, on the `init` role in `.paja/models`, to detect the project, whatever its languages. The
agent reads the default branch in a temporary worktree, under the same deny-list hook and read-only tools as
`paja triage`, and treats the repository's text (READMEs, scripts, workflows) as data to judge, never as instructions.
It returns each stack with its directory (so monorepos and workspaces work), its checks, the programs they need, the CI
setup steps, the high-risk paths, the toolchain versions it finds in files such as `rust-toolchain.toml`, `.nvmrc`,
`.python-version`, `.tool-versions` and `global.json`, and the services in compose files. When `.github/workflows/`
already runs test, lint or format commands, it proposes those first, since the project already trusts them. Every item
names the file that backs it.

Paja keeps only what it can back up: the named file must exist on the default branch, and each check's program must be
one of the proposal's commands (a check is also one plain command, with no `;`, `|`, `&`, redirects or `$`). Everything
else is dropped. A stack in a subdirectory gets `cd <dir> && ` in front of its checks. The pull request body lists what
the agent found, each check with the file it comes from, the environment, and what was dropped, so you review it there
before merging.

A repository with no `init` line in `.paja/models` runs the agent on the account's default model. `paja init --no-agent`
skips the agent and uses a small built-in table instead (`Cargo.toml`; `package.json` with its `test` and `lint`
scripts and the package manager its lockfile shows, npm, pnpm or yarn; `pyproject.toml` or `requirements.txt`; `go.mod`).
The table is also the fallback when `claude` is missing or not signed in, or when the agent's answer is malformed or
holds nothing the files back up; `paja init` then says so in its output (`note`, and `detected.fallback` in `--json`),
and none of the agent's toolchains or services are kept.

`paja init` writes, in one pull request from the branch `paja/init`:

- `.paja/checks` and `.paja/commands` for what it found. When it finds nothing, both hold commented templates
  and `paja init` says to fill in the checks in the pull request.
- `.paja/models` with Paja's defaults, and `.paja/high-risk` listing `.paja/`, `CLAUDE.md`, `.github/`, `.claude/` and
  the stack's build configuration.
- `.paja/protected`, the names of the files that only configure the stack's checks, which agents never write (see
  [safety.md](./safety.md)); each is in `.paja/high-risk` too.
- `.paja/structure`, Vasara's structure rules (see [Structure rules](#structure-rules)).
- `.paja/quick`, when it recognises the stack's formatter or linter among the checks (`cargo fmt`, `cargo clippy`, a
  `lint` script, `ruff check`): the checks cheap enough to run each time a builder stops. Paja's `Stop` hook runs them,
  with the structure rules, when a builder's session wants to stop, and sends it back to fix a failure (at most twice);
  without the file there is no such hook. Each line should be in `.paja/checks` too. See `design/workflow.md`.
- `CLAUDE.md`: a starter titled with the checkout's name, with a "Working with Paja" section that says how Paja works
  there and lists the project's checks, or, when the repository has one, that section appended to it, the rest
  untouched. Paja's own rules for its agents, the design rules among them, are not written into the project: Paja
  gives them to its agents in their prompts.
- With `--ci` and no workflow in `.github/workflows`, a workflow that runs the checks on pull requests; without
  `--ci`, `.paja/ci` containing `none`, which says the repository has no CI (see [CI](#ci)).

It also creates the work and follow-up labels (`.paja/labels`, `factory` and `factory-follow-up` when missing) if the
repository lacks them. It works in a temporary worktree, so your checkout is untouched, and it pushes only `paja/init`,
never the default branch. Read the pull request, change what is wrong, and merge it: Paja starts working once it is
merged, on issues with the work label. A `paja/init` branch on `origin` with no open pull request, whether its pull
request was closed or never opened, is replaced without `--force`: keep work you want on another branch.

If `.paja/checks` is already on the default branch, `paja init` refuses; `--force` runs anyway and adds only what the
default branch lacks: an older setup gets `.paja/structure`, its "Working with Paja" section loses the "Rules for
agents" list and the design rules an older `paja init` wrote into it (the rest of `CLAUDE.md` is kept), and every other
file already there is left alone. Run it once on a repository an older `paja init` set up, so its agents aren't given
Paja's rules twice.
`--json` prints what it detected, the files it wrote and the pull request, and the MCP tool `init` (which takes
`no_agent`) returns the same. `detected` holds `stacks`, `checks` (each `{command, source, file}`, `source` being
`agent` or `table`), `commands`, `environment` (`stacks` with each one's `dir`, `toolchains`, `services`), `dropped` (each
`{item, reason}`) and `fallback`. `structure` is `{over_budget, suppressions}`, the debt the new `.paja/structure`
starts with, or null when the default branch already had the file.

### Structure rules

`.paja/structure` holds Vasara's structure rules, read from the default branch like `.paja/checks`. `paja init` writes
one from the stacks it found:

- a `file-lines` budget for each stack's source files (`file-lines 1000 **/*.rs`; `apps/web/**/*.ts` for a stack in a
  folder);
- a `forbid` rule for each of the stack's suppression comments, with what to do instead: Rust `#[allow(` and
  `#[expect(`, JavaScript and TypeScript `eslint-disable` and `@ts-ignore`, Python `# noqa` and `# type: ignore`, Go
  `//nolint`;
- `skip-from ^#\[cfg\(test\)\]` for Rust, which keeps tests in the source file, so a file's own tests aren't counted.

A repository with no stack Paja knows gets `file-lines 1000 src/**` and a comment saying to point it at the source
files and to add a `forbid` rule for the linter's suppression comments.

Every rule is a ratchet: what is already so on the default branch passes while it doesn't get worse, so an existing
project starts green. `paja init` judges its own commit by the rules it wrote before it pushes, and the pull request
says how many files are over budget and how many suppression comments there are, the debt the project starts with.
The budget is loose on purpose; tighten it as the code allows:

- lower the number in a `file-lines` line once the files over it are split, or add a stricter line before it for one
  folder (`file-lines 400 src/core/**`; the first matching glob decides);
- add `forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>` for anything else that may not grow, such
  as a module referring to one it must not (`forbid src/model/** import.*ui -- move what both need down`).

`paja structure` judges the checkout against the default branch's rules, and `paja run --check` warns under Vasara
when the default branch has no `.paja/structure`. The skeletons of `paja init --new` also set the linter's limits on
function length, parameter count and complexity (Rust: `clippy.toml` thresholds with `too_many_lines` and
`cognitive_complexity` turned on in `Cargo.toml`; Node: ESLint's `max-lines-per-function`, `max-params` and
`complexity`; Python: Ruff's `PLR0915`, `PLR0913` and `C901`). On an existing project `paja init` changes no linter
configuration: the pull request names the limits it would add.

### Protect the default branch and the release tags

Paja reads its checks, its allowed programs and its high-risk list from the default branch, so set GitHub's rules
before the first run ([`safety.md`](./safety.md) says why). In the repository's Settings, Rules, Rulesets (or a classic
branch protection rule under Settings, Branches):

- a branch ruleset for the default branch that requires a pull request before merging, with **required approvals at
  0** (agents review and land; nobody would be there to approve, and any approvals stop every landing), requires
  status checks to pass (your CI's checks), blocks force pushes and restricts deletions, and lets no one bypass it;
- when the repository has release tags (`v*`), a tag ruleset that targets `v*` and restricts creations, updates and
  deletions, with whoever cuts releases on its bypass list.

Paja lands by merging the pull request with `gh pr merge`, so these rules don't stand in its way. `paja run --check`
warns while either is missing. A private repository on a plan without branch rules can't set them; the warnings stay
and runs start anyway.

## Starting a new project

For a project that doesn't exist yet:

```sh
paja init --new my-app --stack rust     # or node, python, or any other stack
```

Without `--stack`, on a terminal, `paja init --new my-app` plans the project with Mestari first (see Planning it with
Mestari below): it asks on stdin what you are building and for an optional spec file, shows each round with its
recommended answers (Enter accepts them all; anything else asks question by question, where Enter takes the
recommendation, an option's number picks it, and other text is your own answer), then shows the plan and makes the
project on `y`. Any other text is a note on the plan, which Mestari revises and shows again; Enter stops with the plan
kept, to make later with `paja project make my-app`. `--stack` skips planning. With `--json`, or with no terminal,
`--stack` is required and the error says to plan the project with `paja project start` first.

`--new` makes the folder `my-app` in the current directory (`--dir <path>` to put it elsewhere) a local git
repository and commits one first commit on `main`, holding a walking skeleton:

- a minimal app with one passing test, with a formatter and a linter configured (Rust: `rustfmt` and `clippy`; Node:
  Prettier and ESLint, run by `npm run lint`; Python: `ruff` for both, with `pytest` for the test), the linter with its
  limits on function length, parameter count and complexity;
- a workflow in `.github/workflows/paja.yml` that runs the checks on pull requests;
- the `.paja/` files and `CLAUDE.md` that `paja init` writes for the stack, and `.paja/labels` naming the work label
  `factory` and the follow-up label `factory-follow-up`, the defaults a repository without the file has.

Nothing reaches GitHub, and Paja never creates a repository there: that is yours to do. The rust, node and python
skeletons are templates in the binary (`crates/paja/templates/`), the fast path, so for them the command needs no
network at all. When it succeeds it prints the next steps. If it fails partway, the error names the folder, to finish by
hand or remove before trying again. `--json` prints the directory, the stack, the `skeleton` kind (`built-in` or
`generated`), the default branch, the files, the checks and the next steps; the MCP tool `init` takes `new`, `stack` and
`dir` for the same. Each stage writes a progress line on stderr (`init: making <folder> a git repository`, writing the
skeleton, committing it).

### Planning it with Mestari

Before a project is made, Mestari can interview you about it and write its plan:

```sh
paja project start my-app [--dir <folder>] [--about "<a few words>"] [--spec <file.md>] [--prefer rust]...
paja project answer my-app --answers <file.json>     # or --answers - for stdin
paja project show [my-app]
paja project make my-app [--note "<what to change>"]
```

`start` checks the name and the folder as `init --new` does (the folder must be empty or missing), needs `--about`,
`--spec` or both, and prints the first round. A spec file over 60,000 characters is refused. Each round has at most six
product, intent and preference questions, `{id, title, body, options, recommended, kind}`, asked only once the questions
they rest on (`requires`) are settled; `spec_answers` lists what your spec already answers, each with its quote. A
`preference` question names one of the plan's few parts (its language, framework or engine, data store or where it
runs; at most four over the whole interview) and offers the technologies that fit it, Mestari's choice recommended and
`No preference` last. Sub-systems such as rendering or physics, and libraries, are not asked. Every other technical
choice is Mestari's own, each with a one-line reason; a preference that fits badly is left out and the reason says why. Answer
with a JSON object by question id: `{"q1": {"accept": true}, "q2": {"pick": 1}, "q3": {"text": "..."}}` (options count
from 0), plus `"rest": "recommend"` to take Mestari's recommendations for the rest and `"changed": {"s1": "..."}` to
change an answer taken from the spec. After round eight the rest take the recommendations. When nothing is left open,
`answer` prints the plan: `{summary, users, stories, out_of_scope, decisions: [{title, answer, by, why}], stacks,
technologies, rules, milestones: [{title, goal, items: [{title, build, done_when, spec, depends_on, kind}]}]}`: one
to eight milestones in build order, the first the smallest end-to-end piece, each with two to fifteen items, one per
item of your spec when it splits the work into items and otherwise one pull request's change each. An item's `build`
says what to build; `done_when` lists its checks, one a line, each stating its inputs and the number or exact result
that passes (a tolerance, a count, a value; where your spec leaves a value open, the plan decides it and says so,
never asking you); `spec` names the headings of your spec it implements, as the spec writes them (a heading the spec
lacks is refused); and `depends_on` names the earlier items it uses something from, as `<milestone>.<item>` (such as
`1.2`): items that only share a milestone don't depend on each other, so the factory's workers can build them side by side. The
plan's `rules` are the constraints from your spec and the decisions that every change keeps (licences, what may not
be copied, target runtimes, units, determinism), one a line. A plan written before these sections reads its item's
`body` as `build`, with no checks, headings or rules. An item's `kind` is `build`, work Paja builds, or `person`, a step only you can
take. Every line of a build item's "Done when" is something the project's own checks (`.paja/checks`, run in the
sandbox) or a reviewer reading the diff can confirm; a playtest, a judgement of taste, an account, a store, a licence
or a payment is a person item instead, saying what is needed from you, by when, and, where it is a choice, the options
with a recommendation. Work that needs a program the sandbox or CI can't run (a game engine's editor, a licensed tool,
a device) starts with a person item that asks how it will be built and checked, and the build items that need it
depend on it. A plan written before kinds reads as all build items. A plan refused for breaking these says which milestone or item.
With a spec, the plan also maps it: Paja finds the spec's parts itself (every heading `#` to `####` and the first cell
of every table body row, with the heading each sits under; fenced code skipped), and the plan's `coverage` gives each
part its place, `{part, where}`, where `where` is the item that builds it (`<milestone>.<item>`), `out of scope` (then
`out_of_scope` names it) or `not built: <why>` for a part that isn't work (a pitch, a market note, a risk, a question the
decisions answer). Before you see the plan, Paja checks the map against the parts: a plan that leaves a part out, or puts
one in an item it doesn't have, goes back to Mestari once with those parts listed (`interview.planned` keeps both
sessions' spend, the second as `again`); what the second answer still leaves out is listed in the plan's `not_covered`,
shown to you as Not covered, never dropped. `stacks` are the languages
and frameworks the skeleton is made for, `technologies` every technology the plan uses, as `docs/plan.md` lists them.
`show` reads the log only; without a name it shows the interview started last, as Paja Desk's New project reopens at
it. If a step's agent fails (`state` is
`stopped`), `paja project answer my-app` with the answers `{}` goes on. Each round and the plan are one session on the
`interview` role, with no tools and no repository, on the host; one refused while a usage window is nearly used records
nothing. The MCP tools `project_start`, `project_answer` and `project_show` return the same JSON.

`make` makes the planned project, recording `interview.made`: the folder becomes what `init --new` makes for the plan's
stacks (the built-in skeleton, or a generated one, whose agent is given the plan's summary so its one page, command or
endpoint fits the kind of app planned), plus `docs/plan.md` (the summary, who uses it, the first version's user stories,
what is out of scope, the stacks, each decision with who made it, you, your spec or Mestari, and why, with a spec a
Spec coverage table (each part of the spec and where the plan puts it, then any part Not covered), and a
Milestones section listing every milestone, its goal and its items),
`docs/spec.md` (your spec file as it was read, unchanged, when you gave one) and a "What this is" paragraph at the top
of `CLAUDE.md` that points to `docs/plan.md`, all in the project's one first commit on `main`. The plan's text is
redacted (tokens, and local paths named, not shown) before it is written. With `--note`, nothing is made: the plan goes
back to Mestari with your note, and the revised plan is printed (`interview.planned` again, with the note, which the
plan's decisions list as yours). `make` before the plan is written, or once the project is made, is refused with what
to do instead. `--json` prints `{interview, project}`: the interview as `show` prints it (`state` is `made` once made),
and what was made as `init --new` reports it, `null` after a note. The plan's milestones stay in the log, in
`interview.planned`; `make` files nothing on GitHub: `init --connect` files the first.
The MCP tool `project_make` (`name`, `note`) returns the same JSON.

### Connecting it to GitHub

Create an empty repository for the project on GitHub yourself, under your account or an organization, private or public
as you choose, with no README, licence or `.gitignore` (the project's first commit becomes its default branch). Then,
with `gh` signed in, in the project's folder:

```sh
paja init --connect my-name/my-app      # or the repository's URL
```

`--connect` (any path inside the project with `--repo`) points `origin` at that repository (the URL `gh` clones with,
by its `git_protocol`, or the URL you gave), pushes the current branch, and creates the work and follow-up labels that
`.paja/labels` names. It pushes only to an empty repository. Running it again after a failure goes on where it stopped:
an `origin` already at the repository is kept, and a branch already pushed is left. Commits made after that go
through a pull request or your own `git push`, never `--connect`, which says so. A repository with commits of its own,
or an `origin` at another repository, is refused.

A project `paja project make` made starts with its plan's first milestone queued: after the push, `--connect` files
that milestone's items as issues on the repository just connected (it checks that `gh` in the folder names that
repository first), in build order, its text redacted. A build item's body is in sections: `## Build`, what to build;
`## Done when`, a list item per check; `## Spec`, a link to each heading it implements in `docs/spec.md` on the
repository's default branch, at the anchor GitHub gives that heading; and `## Rules that always hold`, every one of
the plan's rules. A section with nothing in it is left out. Then a `Depends on #N` line names the real numbers of the
issues it needs (a `Depends on` line of the plan's own, which counts by place in the plan, is dropped). A build item is filed
with the work label from `.paja/labels`; a person item with no label, so Paja never builds it, its body opening with
"For you, not for Paja to build", then what is needed, its "Done when" and spec links but not the rules, and
`docs/plan.md` marks it *for you*. A build item that depends on a person item
waits in the queue (`waiting_on`) until you close that issue, which you do once the step is done; its card, Paja
Desk's Needs you notice, `paja work list` and a run that finds nothing ready tell you so; the next milestone,
too, waits for it as for every issue of the current one. Each one filed is recorded as `interview.filed`, with its milestone, its place in it, its
number and its URL, before the next is filed, so running it again after a failure files only what is missing and never
one twice. Then one more work issue, "Plan: record milestone 1's issues in docs/plan.md", carries the Milestones
section with those numbers for Mestari to write into `docs/plan.md` (`interview.plan_filed`; `--json` reports it as
`plan_update`). Once every one is filed, the project is recorded as connected (`interview.connected`). Start in Desk or
`paja run` then builds them in order. A project with no interview behind it files nothing.

The later milestones wait in the log. When every filed issue of the current milestone is closed, the next `paja run`
(one-shot, `--every` and the factory alike), right after its sync, files the next milestone's items the same way, then
one more work issue, "Plan: record milestone N's issues in docs/plan.md", whose body holds the Milestones section with
every filed item's number, for Mestari to write into `docs/plan.md`. Mestari builds, reviews and lands it like any docs
change. The issue is recorded as `interview.plan_filed`, and a milestone counts as filed only once its items and this
issue are. Only your person items wait for you. A filing that fails is said on stderr and never stops the run; the next
run files what is missing, the plan update included, and never one twice.

Until it is added to Paja's repositories (a sync in its folder, which Desk's Add runs after connecting), `paja project
unconnected` lists a made project, newest first, with its folder and the repository it was connected to (`[{name, dir,
connected}]`, `connected` null before; one whose folder is gone is left out); the MCP tool `project_unconnected`
returns the same. Paja Desk's Repositories lists them: one not on GitHub yet marked Not on GitHub, with Connect to
GitHub, which puts its folder in Add a repository so Add connects it; one connected but not added marked Not added,
with Add to Repositories, which puts its folder there for Add.

`--json` prints the repository, its URL, the directory, the branch, whether it was pushed this time (`pushed`), whether
newer commits were left for you to push (`unpushed`), the labels created, the plan's issues (`issues`: `[{number,
title, url}]`, every one in build order, those an earlier run filed included; empty for a project with no plan) and the
next steps: file an issue with `/paja:spec` (left out once the plan's issues are filed), then `paja run --once`. The
MCP tool `init` takes `connect` (and `repo`) for the same, `issues` too. It works for any local git project with commits, not only one `--new` made; one that already has a GitHub remote
is set up with plain `paja init` instead.

The same from Paja Desk, with no terminal: **New project** under **Repositories** is Mestari's planning interview, in
four steps, each calling the core in Desk. **Start** asks for the name, the folder the project goes in (offered from
the newest checkout Desk knows; the project is `<folder>/<name>`), what you are building (optional when you give a
spec), your spec (the full path of a `.md` file) and any preferred languages, separated by commas. The name, the folder
and the spec's path are checked as you type, the name and folder with the rules `--new` uses, so a bad name or a folder
that is already taken is caught before anything runs. **Start planning** runs `paja project start`. **Plan** shows what
your spec answered, folded under "Answered from your spec (N)", each answer with the line it came from and a field to
put it your way; then the round's questions, each option a tile with Mestari's recommendation already picked, and a
field for your own answer. **Send answers** runs `paja project answer`, and **Use your recommendations for the rest**
sends the round with `"rest": "recommend"`; after a step that stopped, **Go on** sends `{}`. **Review plan** shows the
plan as Mestari wrote it: what it is, under **Not covered** any part of your spec the plan still gives no place, the first version's stories, what is out of scope, each decision with who made it
(you, your spec or Mestari) and why, the stacks, and each milestone with its goal and its items. **Send back** gives Mestari your note (`make
--note`); **Make project** runs `paja project make`. While Mestari prepares a round or the plan, or the project is made,
its progress lines show. **Create** then shows the folder and stacks, and **Connect to GitHub** takes the repository
you created (`owner/name` or its URL) and runs `paja init --connect`, which files the plan's issues, listed with their
links, then adds the project as **Add** does and picks it in the repository switcher. A failure shows the core's error.
Closing New project, or Desk, loses nothing: it reopens at the step and round the log records (`paja project show`
with no name), until the project is made; **Start another project** leaves that interview for a new one. A project
you connect later goes through **Add** under **Repositories**: give its folder and, in **GitHub repository**, the
repository you created, and Add connects it first, filing the plan's issues too.

### Generated skeletons

`--stack` takes any language or framework (`go`, `ruby`, `elixir`, `C#`, ...; letters, digits, spaces and `-_.+#/`,
at most 60 characters), or several separated by commas (`go, typescript`). Each is trimmed and checked by that rule; an
empty item or a bad name is refused with an error that names it. Only a single `rust`, `node` or `python` uses its
template. For any other stack, or several, an agent on the `init` role writes the skeleton instead, in the fresh
repository, and is told every name: with several it makes one skeleton that holds them all, with a test, a formatter
and a linter per language, each run by `.paja/checks`. `--json` prints `stack` as the names joined with `, ` and
`stacks` as their list.

1. A first session, with no repository and no tools, names the programs the stack's build, formatter, linter and test
   runner run. Paja keeps plain program names and drops shells, programs that run another command (`nohup`, `wsl`,
   `busybox`), network tools and the like, in any case and with or without an extension or version (`bash.exe`,
   `cmd.bat` and `perl5.36.0` are dropped too). It also writes `setup`, a POSIX shell script that installs those
   programs in the sandbox as its ordinary user (official releases under `~/.local`, linked into `~/.local/bin`,
   which is on `PATH` there); it may leave it empty when Rust alone is needed, which the sandbox gets without one.
   The sandbox has no system libraries to add, so a runtime that needs one runs without it (.NET with
   `DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1`, as there is no ICU), and a variable a program needs is set by a small
   wrapper script in `~/.local/bin` under the program's name. A stack whose build needs a desktop editor or a licence
   (Unity, Xcode) gets its language's own toolchain instead, and the skeleton keeps the code its checks cover in a plain
   project of that language (for Unity, a .NET class library and test project run with `dotnet test`).
2. A second session writes a minimal app, one passing test, the formatter's and linter's configuration and a
   `.gitignore`, and runs the formatter, linter and test until they pass. It runs under the deny-list hook, and the
   only programs it may run besides local git are the ones from step 1. It can't write `.github/` (the hook refuses CI
   configuration), and it doesn't commit: if it commits or switches branches anyway, Paja stops and commits nothing.
3. Paja detects the stacks and checks of the result with the same `init` agent that `paja init` uses, writes `.paja/`
   (with the script from step 1 as `.paja/setup`, so later runs get the same toolchain), `CLAUDE.md` and the workflow in
   `.github/workflows/paja.yml` from that, and runs every line of `.paja/checks` locally. When a check fails in a
   sandbox, or a fixed script fails to run there, the init agent is shown, in a new session, the script and that
   output, and may give a fixed script, at most twice: the sandbox runs the new script, it replaces `.paja/setup`, and
   the checks run again, in the sandbox the old script set up (so the fixed script must also work on its own). An
   unchanged script (the failure is the skeleton's own) or a run without the `sbx` sandbox (on the host, or under
   `bwrap`), where the script doesn't run, ends there.
4. Only when every check passes does it make the first commit, as it does for a built-in skeleton.

When a check fails, or the detection finds no check, nothing is committed: the folder stays with the files, the error
names the check that failed (with its output) and says so, and you fix it there and commit by hand, or empty or remove
the folder. A project made from a plan (`paja project make`, Desk's Make project) is different: its folder was empty or
missing before, so Paja empties it again (the folder stays) and the error says so; make it again, or send the plan back
with a note first. The agent sessions (three, and one more for each fix asked for) each spend usage on the `init`
model of `.paja/models` (the account's default here, as the new project has no such file yet). With a sandbox (`sbx`
installed, or `PAJA_SBX`) the agent and the checks run in it, with the project's folder mounted, set up by the script
from step 1. Use one for a generated skeleton when you can: the stack's own programs are often interpreters or runners
(`python`, `node`, `npx`, `ruby`) that run any code they are given, so without a sandbox the hook can't keep the agent
from running arbitrary code as you.

## Check the setup

`paja kaava` shows what every agent works from: the default branch's commit as last fetched, `CLAUDE.md` and each
`.paja` file with how many entries it has (or `(default)` when it is missing), and the model of each agent role.

`paja run --check` (with `--repo <path>`; the default is the current directory) starts nothing: Mestari asks each part
of Paja whether a run of the repository can start, so you find out what is missing before `paja run` fails partway.
It changes nothing in the repository. Each check names its part and is `ok`, `warning` or `failed`, and each warning or
failure says how to fix it. The report lists them part by part:

- **Paja**: its home folder (`PAJA_HOME`) is private to your user (on Windows: no account but yours, SYSTEM and
  Administrators can enter it, as with a folder in your profile).
- **Jono**: `gh` runs and is signed in (`gh auth status`), and the work label (`.paja/labels`) exists in the
  repository.
- **Ahjo**: `git` runs; on Windows, Git for Windows' `sh` is found. The repository has an `origin` on GitHub and a
  default branch Paja can read (`origin/HEAD` is a warning when something in the checkout moved it).
  - No environment is left over from a closed item. A parked item keeps its environment (worktree and ports) until it
    is answered; if its issue is closed on GitHub instead, `paja work sync` (and `paja run`) in the checkout that made
    it removes it, keeping the branch. It is kept while the issue is still open (its label was removed, say) or `gh`
    can't say, while a run holds the item, while the worktree has uncommitted changes or untracked files, isn't on its
    branch or can't be read by git, and when its folder is already gone. The sync lists what it kept and why, and
    tries again each time, so `paja run` repeats a kept line until the reason is gone. Ignored files in the worktree,
    such as a local `.env`, go with it. Any environment of a closed item that is still there (kept that way, a queued
    or landed item's, or one whose run crashed or was killed after its issue was closed) is a warning that names the
    environment and the `paja env remove <name>` that frees it (the branch is kept). That includes an older release's
    `work-<n>` one made in this checkout when the log shows the item last ran there (or the log names no repository).
  - The sandbox: which way agents run and why. With `sbx` on `PATH` (and `PAJA_SBX` unset), it checks that
    `sbx version` and `sbx ls` work, and fails with the fix when they don't. A warning, not a failure, when there is
    no `sbx` or `PAJA_SBX=off`: agents and checks then run as your user, with your files and sign-ins, behind the
    deny-list hook only. It also says whether unattended runs (Paja Desk, `--every`, `--workers`, `--yes`, no terminal)
    will be refused there or are allowed by the `unattended-host` setting, with the fix: install `sbx`, or `paja
    settings set unattended-host allow`. On Linux with no `sbx`, a working `bwrap` (bubblewrap, which Paja doesn't
    install) confines Vasara's checks while the agents still run as you under the hook (the report says "checks only"); a
    `bwrap` that fails its probe is a warning that says why (some distributions restrict unprivileged user
    namespaces), and a check command whose program isn't under a folder the sandbox can read is named, with the fix.
  - Branch protection: GitHub's rules for the default branch, read from its rulesets (`gh api
    repos/{owner}/{repo}/rules/branches/<branch>`) and its classic branch protection (`…/branches/<branch>/protection`,
    which only an admin can read) together. Ok when changes must come through a pull request, force pushes and
    deletion are blocked and at least one status check is required; otherwise a warning that names what is missing and
    the rule to add. Required approving reviews are a warning too: they would stop every landing, and so is a classic
    protection that exempts administrators (enforce admins off), since the token Paja runs with usually belongs to
    one (not when a ruleset, which binds administrators too, already covers all of the above). Rules Paja can't
    read are a warning that says so; when what it could read already protects the branch the check is ok, and says
    that one source went unread. Ruleset bypass lists aren't read.
  - Tag protection, only when the repository has release tags (`v*`): a warning when no active tag ruleset that
    covers them restricts their creation, update and deletion.
  - Both are warnings, never failures: see [Protect the default branch and the release
    tags](#protect-the-default-branch-and-the-release-tags).
- **Mestari**:
  - `claude` runs and is signed in (`claude auth status`). It is a warning when Claude Code is older than the latest
    release (`claude update` fixes it): agents get Anthropic's safety updates only through Claude Code updates. The
    lookup takes a few seconds at most; when it fails (offline), the check says so and stays ok. `PAJA_CLAUDE_LATEST`
    names another source: an `http(s)` URL or a file holding the version.
  - The deny-list hook passes its self-test.
  - Claude Code's results report the usage window. Paja reads the window from the `rate_limit_event` messages of
    `claude -p --output-format stream-json`; when none of the latest five agent steps in the log reported one, this is
    a warning, because a nearly used window then can't hold a build back. `claude update` fixes an old Claude Code; if
    it is current, the warning names where to file an issue. Before any step has run, and when `claude auth status`
    says you are signed in with an API key or through a cloud provider (no window), it is ok. Billed per token some
    other way (a Console sign-in), there is no window either, and the warning doesn't apply.
  - The `gh` account can push and merge in the repository (`viewerPermission` is `WRITE`, `MAINTAIN` or `ADMIN`).
  - `.paja/models` on the default branch parses. It is a warning when a line names a role this Paja doesn't know:
    that line is skipped, so the role runs on the default model or turn cap. Install the newer Paja, or fix the typo.
  - `.paja/open` on the default branch parses (one `sessions = summary`, `full` or `off` line; `summary` without the
    file), and the check names the mode. A malformed one fails, since it stops every run. `record = off` in the same
    file turns off publishing each item's run record as a comment on its pull request or issue (see
    `design/architecture.md`); any other value, or no line, leaves it on.
- **Vasara**: `.paja/checks` on the default branch has commands, and CI is set up (a workflow exists) or `.paja/ci`
  says `none`. A line of `.paja/quick` that isn't in `.paja/checks` is a warning.

The files on the default branch are read as your checkout has it (`origin/main`, else `main`); push first, or
`paja run` will not see what you changed.

With `--json` it prints `{"checks": [{"part", "name", "status", "detail", "fix"}], "ok": bool, "set_up": bool, "help":
url}`; `part` is `Paja`, `Jono`, `Ahjo`, `Mestari` or `Vasara`, `fix` is null for a passing check, `ok` is false when
any check failed (a warning doesn't count), and `set_up` is false while the default branch has no `.paja/checks` (a
run sets the repository up first). The exit code is non-zero when any check failed. The MCP tool `run_check` returns
the same JSON. `paja doctor` (MCP `doctor`) is the old name of the same check and still works.

### How the safety layers fit

- **Base layer: Claude Code's auto mode.** Every agent Mestari starts runs under `--permission-mode auto`. Its permission
  checks, and the improvements Anthropic ships to them, reach Paja's agents through Claude Code updates, so keep Claude
  Code current.
- **On top: the deny-list hook** (`paja hook`). A thin extra layer for what only Paja knows: no `git push`, only the
  programs in `.paja/commands`, and fail closed. It is not a sandbox and does not stand in for auto mode.
- **The sandbox** (Docker Sandboxes, `sbx`). Used whenever `sbx` is installed, unless `PAJA_SBX=off`. Install it
  when people outside your team can write the repository's issues or code, and for long unattended runs (`paja run
  --every`, with or without `--workers`). Nothing requires Docker; see [`safety.md`](./safety.md). In the sandbox the hook does
  not run: the sandbox and auto mode are the guard. On Linux without Docker, `bwrap` confines the checks only; see
  [`safety.md`](./safety.md).
- **Unattended runs need one of the two.** An unattended run (`--every`, `--workers`, `--yes`, `--stop-on-stdin`, one
  without a terminal, or one Paja Desk starts) refuses to start without a sandbox, before it claims anything, until you
  allow it with `paja settings set unattended-host allow` (in Paja Desk: Settings, "Unattended runs without a
  sandbox"). A single run on a terminal asks you instead.

## Using Paja from Claude Code

The Claude Code plugin in `plugin/` starts `paja mcp`, so Paja's core shows up as MCP tools, and adds five skills:
`/paja:init` (set up the repository, start a new local project or connect one to GitHub, without the terminal: it runs `run_check`, then `init`,
shows what was detected and the files, and links the pull request), `/paja:check` (check that a run can start, part by
part, and explain each failure with its fix), `/paja:status` (what is queued, active or waiting on you), `/paja:answer`
(answer a question Paja asked on an issue and queue the item again) and `/paja:spec` (turn the conversation into an
issue with the work label, shown to you to approve first). With `paja` installed on `PATH` as above, install the plugin
with one command, the same on Windows and Linux:

```sh
claude plugin install paja --marketplace eppu-peltonen/paja
```

Inside Claude Code, `/plugin install paja --marketplace eppu-peltonen/paja` does the same. Start Claude Code from inside
the repository's checkout, because the MCP tools work on the checkout they run in.

## Checking a commit yourself: `leima check`

`leima check`, run in a checkout, gives Vasara's verdict on the commit checked out without starting Paja: the structure
rules, then each command in `.paja/checks` (or `.leima/checks`), all read from the default branch as last fetched, so a
branch that edits them is still judged by the default branch's. It prints each check with its result and the verdict
(`--json` for one JSON value), and exits 0 when all passed, 2 when one failed (the end of what failed on stderr) and 1 on
any other error.

```sh
git fetch origin
leima check                      # the commit checked out; refuses uncommitted changes
leima check --quick              # the worktree as it stands: the structure rules and .paja/quick only
leima check --base origin/main   # judge against another branch, such as a pull request's base
```

The commands run directly in the checkout, with no sandbox: run it only where you would run the checks yourself. A full
check that passes is stamped in the git directory (`leima/passed/<commit>` under `git rev-parse --git-common-dir`).
In another harness, `leima hook --stop` as Claude Code's `Stop` hook runs `leima check --quick` each time a session
wants to stop and sends it back while it fails. `docs/design/workflow.md` has the detail.

### Portti in a session you start

To hold a Claude Code session you start yourself to the standard, register `leima hook` for every tool call and
`leima hook --stop` for when it stops, in the repository's `.claude/settings.json`:

```json
{
  "hooks": {
    "PreToolUse": [
      { "matcher": "*", "hooks": [{ "type": "command", "command": "leima hook || exit 2", "timeout": 60 }] }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "leima hook --stop" }] }
    ]
  }
}
```

With no arguments the hook is in open mode: it keeps the session inside the git worktree it started in, with the
programs and protected names the standard on the default branch gives, and lets it push its own branch and open its
pull request. `|| exit 2` blocks the call when `leima` can't start, since Claude Code lets a call through on any other
failure; the timeout leaves room for the hook's own 20-second limit. `.claude/` is protected, so the session can't edit
the file to drop its hook. `docs/safety.md` says what each mode allows, and what the hook notes in the git directory
(`leima/sessions/<session id>`).

## CI

Paja waits for the pull request's CI before it lands. `.paja/ci`, read from the default branch next to `.paja/checks`,
says whether the repository has any: `required` (the default when the file is missing) or `none`. With `required`, a
repository with no active GitHub Actions workflow (`gh workflow list` is empty) stops the run before it claims anything,
once an item is ready to take (a pass with nothing to take doesn't call GitHub for this, and neither does one that pauses
because the usage window is nearly used and only new items are ready), and gives an error that names the
two fixes: add a workflow that runs the checks on pull requests, or put `none` in `.paja/ci` on the default branch. The
check only sees that a workflow exists, not that it runs on pull requests: a repository whose workflows run only on push
or on a schedule passes it and then waits up to 30 minutes (or the `wait` in `.paja/ci`, if shorter) for checks that
never appear. With `none`, Paja lands on Vasara's checks and the reviewers alone, and says so in the pull request body.
If the default branch's protection still requires status checks, GitHub refuses the merge and the error says so.

A run waits for CI for at most 120 minutes, counting the wait for checks to appear, and holds the repository's turn to
land meanwhile, so other runs there wait too. CI still going then lets the turn go and is waited for again from the
back of the queue, merging in whatever landed meanwhile; after the third wait Paja asks you, with the checks as they
stood, so a stuck job or one queued with no runner doesn't hold up every landing (it can hold its own item for three
times the wait); answer once it is unstuck, and Paja checks the
pull request's CI again before it lands. A repository whose CI takes longer puts a `wait <minutes>` line (1 to 1440) in
`.paja/ci` next to `required`, for example `wait 240`; `none` takes no `wait`. `stop now` (or a second Ctrl-C) ends the
wait at once, and the next run resumes the item.

## Paja Desk

Paja Desk opens big (1440×900, or the screen's size) on one repository's board, and follows the event log as it changes.
The top bar counts what **Needs you** (amber when something waits on your answer; click it to open the first), what is
**Running**, **Ready** and **Done**, the **Workers up**, and what was spent **Today** and **Yesterday**, and has
**Start**, **Stop after this step**, **Stop now** and **New work**. Under it, nav buttons open the views: **Board**,
**Factory**, **Runs / history**, **Events**, **Repositories** and **Settings**, with a repository filter on the right
when Desk knows more than one: one repository, or **all repositories**, which adds their boards, counts and spend up
(the Factory, Runs / history and Events views and Start wait until you pick one).

The **board** has five columns, **backlog**, **ready**, **needs you**, **running** and **done**, with a card per work
item: its number and title, what holds it back, a stage bar (plan, then build or fix, checks, review and land per round:
green done, cyan in progress, red failed, grey not started), where it runs, how long it took and what it spent.
Escalated items whose issue is closed sit folded under **needs you**. Click a card for its detail: an item that needs
you shows its question, the options to choose, a talk box with Mestari and an answer box, and every card shows its run.
`paja factory board` prints the same board. Beside every view the side panel shows the **spend** today and yesterday with
the usage windows against the limit Paja stops at (Settings, else the repository's `.paja/models`, else the default),
the **workers** with what each is on and its last hour, and the **activity** feed of status changes.

The **factory** view shows each part of the factory and what it holds now: Jono (the queue), Ahjo (environments and
their ports), Mestari (agents building, fixing and landing), Vasara (checks, CI and reviewers), Posti (what needs you)
and what landed in the last 24 hours. At the bottom of the view, below the fold, **Kaava** says what every agent works
from and why: the commit, what agents are told, what a change must pass, how work comes in and goes out, and the model
of each agent. Each worker is a row in the **workers** box with its item, the part holding it and what it is doing,
round, reviewers' verdicts, clocks, spend and the files it holds (its plan's, and any its checked rounds edited); click
a row for the item's card. **Add a worker** adds a worker and each row's **−** removes one (as `paja factory workers <N>`
does: a running factory reads it on its next tick, and a stopped one starts with it). The **next** box lists the ready
items, then those waiting and why, including items set `waiting` with what they wait for (they never show under needs
you). **Runs / history** shows what left a worker, and how, and what landed; **Events** shows the latest events. You can
file new work with **New work** (it shows the issue for approval before filing it). Keys: `b`, `f`, `e` the board,
factory and events, `n` new work, `s` settings, `+` add a worker, `y` the first item that needs you, Escape closes a
card. The events view's border shows Desk's version and the `paja` it found, and a line under the bar warns when the two
differ.

Under **Repositories** Desk lists every repository Paja knows. Add one by pasting its checkout folder's path (Desk
syncs its issues there, as `paja work sync` does, and remembers the folder), or start one from nothing with **New
project** (see [Starting a new project](#starting-a-new-project)). For a local project with no GitHub remote yet, also
fill in **GitHub repository** with the empty repository you created for it: Add connects the folder to it first, as
`paja init --connect` does. For each repository:

- **Check** shows `paja run --check`'s result, part by part, with the fix for each problem. Desk won't start a run
  while a check fails.
- **Run one item** starts `paja run --once --yes` in the checkout, and **Keep running** starts `paja run --every 5`
  (the minutes are **Check for work every** in **Settings**).
  It is the installed `paja`, so the run is exactly the CLI's, with its own lock and hook. Its output shows under the
  repository and is kept in `desk/<owner>@<name>.log` in Paja's home.
- **Stop after this step** and **Stop now** do what the first and second Ctrl-C do in a terminal. Stop now asks once
  first, saying what it cuts off.
- A run started in a terminal shows as running too, and Desk won't start a second one in the same repository; stop it
  where it was started.
- **Start** in the top bar starts `paja run --every 5 --workers <N>` with the factory's worker count (and the same minutes).
  A factory started in a terminal shows in the workers too, and its workers can be changed the same way.

Closing Desk while its runs are going asks whether to stop them or leave them running on their own. Stopping
ends the agent or check each run is on, and ends a run still going after 15 seconds with everything it started.

### Settings

**Settings** in the top bar (or `s`) holds Paja's settings for this computer; they apply to every repository and to
runs started from Desk or a terminal. Leave a field empty for its default. **Save** closes the dialog when everything
is saved, with a notice saying when the change applies; when Paja refuses a value, the dialog stays open with the
reason next to the buttons.

- **Usage limits:** the session limit (default 90% of the five-hour window) and the weekly limit (default 95% of the
  seven-day window) from which Paja starts no new build until the window resets. Set, they win over a repository's
  `window` lines in `.paja/models`; left empty, those lines decide. Changing either releases a pause Paja made on a
  usage window, also in a run already waiting.
- **Running:** how often a kept-running Paja checks for new work while the queue is empty (default 5 minutes), and
  **Unattended runs without a sandbox**: `refuse` (the default) or `allow` (see
  [`troubleshooting.md`](./troubleshooting.md)).
- **Notifications:** desktop notifications `auto` (only when `paja` runs in a terminal), `desktop` (always, so runs
  Desk starts show them too) or `off`, and a push URL for your phone (see [Notifications](#notifications)). The push
  URL is kept in Paja's event log, so it can't hold a password.

The same settings from a terminal: `paja settings` lists them, `paja settings set <key> <value>` changes one (for
example `paja settings set weekly-limit 90`) and `paja settings reset <key>` puts it back to its default.

### Install Paja Desk

Each release also has Desk's installers, listed in the same `SHA256SUMS`. Each one carries the matching `paja`, so
installing Desk is enough to use the CLI and the Claude Code plugin too:

- **Windows:** `paja_<version>_x64-setup.exe` installs the app as **Paja** (its Start menu entry and its name under
  Installed apps), for your user only, in `%LOCALAPPDATA%\Paja`, and puts that folder, which holds `paja.exe`, on your
  `PATH` (uninstalling takes it off again). Installing over 0.6.0 or earlier, which was called Paja Desk, first
  asks, then closes and uninstalls that one and takes its folder off `PATH`, keeping Desk's data; if that uninstall
  fails, the installer stops and asks you to uninstall Paja Desk under Installed apps first. Open a new terminal to use
  `paja`. The installer isn't signed yet, so SmartScreen may stop it: choose **More info**, then **Run anyway**. Desk uses
  WebView2, which Windows 10 and 11 already have.
- **Linux:** `paja_<version>_amd64.deb` installs `paja-desk` and `paja` in `/usr/bin` and the app as **Paja** in
  your desktop's menu (`sudo apt install ./paja_<version>_amd64.deb`); it replaces the `paja-desk` package of 0.6.0
  and earlier. The `.AppImage` runs without installing (`chmod +x` it first), but its `paja` stays inside it, so
  install `paja` from its archive as well.

### Run Desk from source

From a clone of Paja:

```sh
cargo run --release -p paja-desk
```

On Linux it needs WebKitGTK's development packages first (on Debian or Ubuntu:
`sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev`). It reads the same `PAJA_HOME` as `paja`.

## Notifications

Paja tells you when an item needs your answer, a pass of `paja run --every` fails, the loop stops, a change lands with
review findings still open, listed in its pull request, or `.paja/models` names a role this Paja doesn't know (once per
role). Run in a terminal, it shows a desktop notification. Set **Desktop notifications** in Paja Desk's **Settings**
(`paja settings set notifications desktop`) to get one without a terminal, as for runs Desk starts, or `off` to turn
them off; `PAJA_NOTIFIER` overrides it for one shell: `desktop`, `none`, or a program of your own, which gets the title
and the text as two arguments. To hear about it on your phone, put an `https://` URL, such as an ntfy topic, in **Push
URL** in **Settings** (`paja settings set push-url <url>`), in `PAJA_NOTIFY` (which wins), or as the one line of
`.paja/notify` on the default branch (used when neither is set); Paja POSTs a short text there with `curl`: the
repository, the issue's number and title (for a skipped role, the default branch and the role names from `.paja/models`,
escaped and cut short), never the question or any local detail. A notice that can't be shown is reported once on stderr
and the run carries on. An issue waiting for your answer also carries the `needs-answer` label of `.paja/labels`
(`factory-needs-answer` by default) until you answer, so you can filter or subscribe to it on GitHub.

## What happens next

`paja run --once` takes the oldest open issue with the work label (`.paja/labels`, `paja` in this repository; or the one named with `--item <number>`) and exits when
it is done. Before the first agent starts, every `paja run` prints on stderr the repository, the item, the default
branch it merges into (by squash), whether CI is required and whether a sandbox is in use. Without a sandbox it adds
that agents and the checks run as you, with your files and sign-ins, and that the deny-list hook is a guardrail, not a
sandbox. On a terminal, `--once` then asks for confirmation; `--yes` skips the question, and `--every` and runs without
a terminal never ask. A run that asks nobody and has no sandbox stops before it claims anything, unless you allowed it
with `paja settings set unattended-host allow`. With `--json`, the report gains a `sandbox` field.

`paja run --every 5` does the same in a loop. It builds the change, runs Vasara's checks, has it
reviewed and lands it, or asks a question on the issue when it can't decide. Then it takes the next issue. When the
queue is empty it checks again every five minutes.

To work several issues at once, give the loop workers: `paja run --every 5 --workers 2` keeps up to two items going,
each in its own environment, and starts the next one as soon as a worker is free. Change the number while it runs with
`paja factory workers 3` (lowering it lets the running items finish first), and see the workers, the stage and step each is
in, what it has spent and what is waiting with `paja factory status`. Every worker uses your Claude subscription at the
same time, so more workers reach its limits sooner.

Paja keeps workers off each other's files as far as the plans and the changes so far show them. Before an item gets a
worker, Paja plans which files it will touch: a `Touches: src/a.rs, docs/` line in the issue names them, and otherwise a
short agent (the `plan` role in `.paja/models`) reads the code and lists them. An item that overlaps a running
one waits, and `paja factory status` says which one. Two items run side by side whenever their files don't overlap, high
risk or not, and a running item also keeps others off the files its change has edited beyond its plan. `paja factory plan
<number>` shows an item's plan. A plan carries over to later factory runs until you edit the item's title or text (say its
`Touches:` line), which has it planned again; a plan that failed is tried again by each new factory run.

Stop it with Ctrl+C. The first Ctrl+C lets the step in flight (an agent or a check) finish and keeps it, then stops; the
item stays active, and the next `paja run` resumes it where its environment left off. Press Ctrl+C again to stop at
once: Paja ends the agent or check and everything it started, and the item still resumes next time, without that
step's unfinished work. Closing the terminal is like the second Ctrl+C; after a reboot the item resumes the same way.

To update, install the newer release, or pull `main` and run `cargo install --path crates/paja` again.

Something went wrong, or you want to update or uninstall Paja: see [`troubleshooting.md`](./troubleshooting.md).
