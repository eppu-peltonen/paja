# Changelog

Each release's section becomes its release notes. Add what a change means for someone using Paja under Unreleased;
when tagging `vX.Y.Z`, rename Unreleased to `X.Y.Z` (the release workflow reads that section) and start a new one.

Versions follow semantic versioning (`MAJOR.MINOR.PATCH`), applied strictly. Pick the number from what Unreleased
holds, not from how big the release feels:

- **Minor** (`0.6.1` to `0.7.0`): the release adds anything new, a command, an option, a screen, a setting or a
  behaviour, or changes how an existing one works other than to fix a bug. While Paja is below 1.0, a breaking change
  (a removed or renamed command, flag, JSON field or file, or an event log an older `paja` can't read) is also a
  minor release, and its entry says what to do about it. From 1.0 on, a breaking change raises the major number.
- **Patch** (`0.6.1` to `0.6.2`): the release only fixes bugs, with no new feature and nothing that breaks.

One new feature among many fixes still makes the release a minor one. A version that is tagged is never re-cut: a
release given the wrong number keeps it, and the next one is numbered from it by these rules.

## Unreleased

## 0.12.0

This is the last release that contains the factory (`paja`, Mestari, Jono, Ahjo, Posti, Huolto), which is being
archived. Leima, which is in the same archive, continues with its own releases.

- **Leima, a new `leima` command, holds a repository to its standard without the factory.** It is in the same release
  archive as `paja`, and is used from Claude Code sessions you start yourself. `leima kaava` prints the standard in
  effect on the default branch. The entries below give its other parts; the quickstart's "Leima without the factory"
  shows how to start.
- **A repository's standard can live in `.leima/`.** Its seven files (`checks`, `quick`, `structure`, `protected`,
  `high-risk`, `boundary`, `commands`) are read from `.leima/`, or else from `.paja/`, so a repository set up by
  `paja init` works as before; `paja run` and `paja init` take a standard in either folder as set up. Having them in
  both folders is an error that says to move them into `.leima/`. The factory's own files (`models`, `labels`,
  `setup`, `huolto`) stay in `.paja/`. When a file of the standard can't be read, `paja run --check` names that file.
- **`leima check` runs a repository's checks on the commit checked out.** It judges the structure rules, then each
  check, by the standard on the default branch (or `--base`), prints one verdict (`--json` too), and exits 0 when all
  passed and 2 when one failed. It refuses uncommitted changes. `leima check --quick` judges the worktree as it
  stands by the structure rules and the quick checks only, and `leima hook --stop`, as Claude Code's `Stop` hook,
  runs it each time a session stops.
- **`leima hook` guards a session you started, not only the factory's.** Run with no arguments as Claude Code's
  `PreToolUse` hook, it keeps the session to its worktree and the programs the standard's `commands` file lists, and
  refuses a write to a name `protected` lists. The session may push its own branch to origin, open a pull request,
  read pull requests and issues with `gh`, and run `leima land`, `check`, `status` and `review`. Other pushes, forced
  pushes, other `gh` commands, `gh`'s `--jq` and `--template`, `leima approve`, and `claude`, `codex` and `paja` are
  refused, as are a checkout, switch, fetch or pull: you move between branches yourself. `docs/safety.md` lists what
  it allows and what it can't see.
- **A review counts only when it comes from a session that wrote nothing.** `leima review` keeps a reviewing session's
  verdict on a commit, and `leima status` shows the verdicts on the branch's head, whether each counts and what the
  change still needs: one verdict at standard risk; on a high-risk path two from two makers, or one and yours; on a
  boundary path your boundary approval as well. `leima approve` records your approval of one commit and works only
  at a terminal, never from a session.
- **`leima land` merges a pull request only when its head commit has what the standard requires:** the same commit
  locally, on origin and as the head, the default branch's tip in it, a pass of `leima check`, the verdicts and
  approvals, and green CI. Otherwise it changes nothing and exits 2 with what is missing and who supplies it. It
  keeps one record comment on the pull request and labels one that waits for you `needs-owner`.
- **Every high-risk change the factory builds now waits for your approval.** Its two reviewers are Claude Code
  sessions, one maker's, so Paja takes your approval as the second view: the pull request is opened and labelled
  `needs-owner`, and Paja asks you with reason `high_risk`, as it already did for a boundary change. Answer
  `approve` to land that commit. Before, two agreeing reviewers landed a high-risk change that touched no boundary
  path.
- **`leima init` sets a repository up for Leima, and `leima doctor` says whether the set-up holds.** `leima init`
  writes, on the branch `leima/init`, only what is missing: the standard in `.leima/` (nothing when `.paja/` holds
  one), the hooks in `.claude/settings.json`, a CI workflow that runs `leima check` on every pull request, and a
  section in `CLAUDE.md` or `AGENTS.md`. It commits nothing. `leima doctor` reads the default branch and exits 2 when
  a part fails, with the fix for each. `paja run --check` judges the standard and its guarded paths the same way.
- **.NET is a recognised stack.** `leima init`, and `paja init` when it falls back to its built-in table, find a
  solution, a project or a `global.json` and write the checks for it.
- **Leima's skills carry work from an idea to a landed change.** A second Claude Code plugin, `leima`
  (`claude plugin install leima --marketplace eppu-peltonen/paja`), has the skills `setup`, `plan`, `build`, `review`
  and `land`, each ending with the step that follows it. `docs/workflow.md` shows the steps, which need a new session
  and what you approve yourself.
- **A builder can't finish while the quick checks fail.** A new file of the standard, `quick`, lists the fast checks
  (a formatter, a linter). When a builder's session stops, Paja runs them and the structure rules on its worktree and
  sends the session back with the failure, so these no longer cost a build round; after the third failure the session
  may stop and Vasara judges the commit. `paja init` writes the file with the formatter and linter checks it
  recognises, and `paja run --check` warns about a quick check that isn't among the checks.
- **Without Docker, an agent's shell commands run in Claude Code's own sandbox** on Linux and macOS: no network, and
  your home folder unreadable except the worktree, its git directory and the toolchain. Linux needs `bwrap` and
  `socat` on `PATH`. Paja tests the sandbox before a run's first agent and stops, naming what to install or update,
  when a command can get out; `paja run --check` runs the same test. A build that has to download a dependency fails
  there, so build once outside the run first. `PAJA_BWRAP=off` leaves the agents' commands unconfined, as it does the
  checks.
- **Paja Desk is archived, and a release no longer has its installers.** The desktop app's code and docs are kept in
  `archive/`, and nothing builds or releases it; 0.11.0 is the last release with a Desk installer. An installed Desk
  keeps running the `paja` it was installed with. To use this release, install `paja` from its archive as
  `docs/setup.md` shows, and use the commands where you used Desk: `paja run`, `paja factory board` and
  `paja settings set`.
- **The rules Paja gives agents each say why they hold**, so an agent can apply one to a case the rule doesn't name.

## 0.11.0

- **Paja no longer merges before CI has really finished.** GitHub lists only the checks that exist, so a job still
  queued for a busy self-hosted runner could be missing, and Paja merged without it. Paja now also waits for every
  check that ran on the pull request's earlier commits or on the pull request last merged into the default branch. A
  workflow must therefore start its jobs on every pull request (no `paths` filter). If you rename or remove a check,
  merge the pull request that does it yourself.
- **A cancelled CI check never counts as passed.** Paja looks once more a minute later, then asks you, naming the
  cancelled checks, instead of merging.
- **A full sandbox disk no longer costs build rounds.** When a check fails because the sandbox's disk is full, Paja
  frees what is safe to remove and runs the checks again, without using a round or calling the builder. If the disk
  stays full for 30 minutes, the item waits for you, with the largest folders named. A new item starts beside others
  only when there is room for its build; until then `paja factory status` and Paja Desk say it waits for disk space.
- **Finished items and test runs leave nothing behind in the sandbox.** An item's build and temporary files go as soon
  as it lands or is parked, and programs a check or an agent leaves running are ended with its step.
- **A flaky test doesn't cost a round.** A failed check command that left the worktree as it was is run once more on the
  same commit. If it passes then, the change goes on, and the first failure is recorded as a problem in the run record
  and Desk, and told to the reviewers.
- **Failed checks are faster to fix.** The builder now gets the end of both the check's output and its error output, so
  noise no longer hides the failing test's name. It runs the tests its change needs and leaves the full suite to
  Vasara, and Vasara judges the structure rules before it runs the slow check commands.
- **"Pool" is now "factory".** Paja Desk, the command line and the docs say "factory" and "workers", and `paja pool` is
  now `paja factory`. The old name keeps working for one release, so change scripts that use it. The MCP tools'
  names, such as `pool_status`, and the JSON's keys stay as they were; texts in the JSON, such as a waiting item's
  `why` (`no factory is running`), now say "factory".
- **Work that waits on an issue only you can close says so.** Such an issue is an open one without the work label, such
  as your own step in a plan. The waiting item's card reads `waits on you: close #16 when it's done`, and Paja Desk's
  Needs you notice, `paja work list` and a run that finds nothing ready name each such issue once, with its title,
  link and the items it holds. Work items carry them as `waiting_on_person`, and `paja factory board` as
  `waits_on_you`.
- **Desk's Activity feed stays readable in a narrow side panel.** Each line is two rows, with the report at full width.
- **The `project_answer` MCP tool describes the plan correctly**: milestones of items, not three to eight issues.

## 0.10.0

- **A new project's plan comes in milestones.** The planning interview splits the work into up to eight milestones of
  2 to 15 items each, one item per change a builder can finish, and each item of your spec becomes one item of the
  plan. `paja init --connect` files only the first milestone; when every issue of a milestone is closed, the next
  `paja run` files the next one, with a work issue that records its issue numbers in `docs/plan.md`. Paja Desk's
  Review plan lists the milestones and their items. Breaking: in `paja project --json` (and the `project_show` MCP
  tool), the plan's `issues` list is now `milestones`, each with `title`, `goal` and `items`; an item's `body` is now
  `build`, with new `done_when`, `spec` and `kind` fields, and its `depends_on` names items as `"<milestone>.<item>"`
  strings instead of numbers. Plans already in the log read as one milestone, but a plan written by 0.10.0 can't be
  read by an older `paja`: don't go back to 0.9.x for a project planned with 0.10.0.
- **The plan covers your whole spec.** Paja finds every heading and table row of the spec and checks that the plan
  maps each to the item that builds it, to out of scope, or to "not built" with a reason. A plan that misses parts is
  sent back once; what is still missing is shown as Not covered in `paja project`, in `docs/plan.md` and in Desk's
  Review plan, never dropped silently.
- **Steps only you can take are filed for you.** A plan item is either built by Paja or is yours: a playtest, an
  account, a licence, a choice, or how to build what the sandbox can't run. Yours are filed with no work label and
  open with "For you, not for Paja to build"; build items that need them wait until you close them. A build item's
  "Done when" holds only what the checks or a reviewer can confirm.
- **Plan issues are easier to build and judge.** Each build issue has Build, Done when (exact pass bars, the plan
  deciding values the spec leaves open), Spec (links to the sections of `docs/spec.md` it implements) and Rules that
  always hold (the spec's constraints every change keeps). Items depend on each other only where one uses what
  another makes, so more can be built side by side.
- **The interview asks fewer technology questions.** It asks your preference only for the few parts a stack is named
  for (language, framework or engine, data store, where it runs); libraries and sub-systems are chosen in the plan.
- **A project's toolchain follows its plan, and a run fixes it without you.** A new project's setup script and CI
  install the toolchain version the plan names, and its modules have the plan's names. When an item's checks can't
  run because the environment installs the wrong toolchain, the run proposes the change to `.paja/setup` and the CI
  toolchain version, has two reviewers read it, and lands it as its own pull request once CI passes; one that touches
  the safety boundary waits only for your approval. You are no longer asked to edit those files yourself.

## 0.9.3

- **An answer to a stopped or arbiter-answered item now reaches the builder.** When a run was stopped and you answered
  the item with `paja work answer` (or the arbiter answered an escalation itself), the next run resumed the builder's
  session with only "your earlier session was interrupted", so it went on with its old plan and ignored the answer.
  The resumed session now gets the latest answer recorded since it started, and is told that the answer wins.
- **Agents no longer spend hours on one change or slow down every check.** A test a change adds that runs for more
  than a few minutes stays out of the everyday checks, with a quicker test of the same behaviour in its place, and a
  benchmark or measurement runs only as often as its answer needs. A long run that an issue itself asks for comes to
  you first. Both arbiters now follow Paja's rules for agents too.

## 0.9.2

- **A .NET, Java, Ruby or Elixir project can restore its packages in the sandbox.** Docker Sandboxes' own allow list
  blocked NuGet (`api.nuget.org`), the .NET SDK download, Maven Central's `repo1.maven.org`, Adoptium, the RubyGems
  index and Hex's repository, so a C# skeleton's `dotnet build` failed with NU1301. Paja now allows those hosts for
  each of its sandboxes only, every time one starts; other sandboxes are not changed (with `PAJA_SBX_NAME`, the one
  it names gets the rule).

## 0.9.1

- **A new project whose skeleton's checks fail in the sandbox gets its setup fixed instead of failing.** When a
  generated skeleton's check fails in the Docker sandbox (as a C# skeleton's `dotnet test` did, with no ICU there), the
  init agent sees its setup script and the failure and may fix the script, at most twice, before Paja gives up and
  empties the folder. The setup script it writes now runs .NET without ICU, and a Unity project's checks run on a plain
  .NET library and test project, since the Unity editor can't run in the sandbox.

## 0.9.0

- **An agent can report a problem with its environment, and you see it.** When an agent finds something it needs broken
  or missing (a program, a file, a permission, a check), it says so: the builder with a `PAJA-PROBLEM:` line, a reviewer
  in its answer, and every other role (planner, arbiters, spec writer, triage, Huolto, the interview, init's agents) the
  same way. A report changes no verdict. It is recorded as `run.problem`, listed under its step in `paja work record`
  and the published run record, shown in the board feed (in `paja pool board --json`, a feed line with `to: "problem"`,
  its `problem` text and `role`; `number` is null for a report from outside an item's run) and as a mark on the item's
  card in Paja Desk, and the first one of a run sends a Posti notice. Three or more commands refused by the deny-list
  hook in one step are recorded as a problem naming the programs, and `paja run --check` warns when two runs reported
  the same problem within a week.

- **An agent is told its turn limit, and a build that reaches it hands over.** Every agent that uses tools is told its
  turn cap in its prompt, and under the host's hook the agent hears how many turns it has used at half, three quarters
  and nine tenths of it (`paja hook --turns <cap>`). A builder that won't finish commits what works and names what is
  left in `Left:` lines; a build stopped at its cap hands its commits and those lines to the next session instead of
  starting again, and a second stop escalates with them. `paja usage` shows, per role, the steps that ended near
  (`near`) or at (`hit`) their cap, in `turn_limits` with `--json`.

- **A review finding binds the builder to its check, not to the reviewer's fix.** In a fix round the builder settles
  every finding so that its check holds, takes the reviewer's fix as a suggestion it may improve on, and changes nothing
  else; a finding settled another way is named in a `Settled:` line (an older `Deviated:` line is still read). The
  re-review judges each finding by whether its check holds, not by whether the suggested edit was made.

- **Desk's Run tab shows each round's verdict as a status indicator.** After Round N, the round's verdict (its
  reviewers' verdicts read as one) shows as a status indicator, a run record that can't be read shows as an error, and
  the near-limit usage figure no longer turns the warning colour.

- **Desk's factory view takes its sizes from the design scale.** The handle rows between regions, and the heights of the
  run record and the check log, use the scale's steps.

## 0.8.0

- **Breaking: stack recommendations are gone; Mestari's planning interview plans a new project.** `paja init
  --recommend` and the MCP tool `init_recommend` were removed. `paja init --recommend` now fails and names `paja
  project start <name> --about "<what you are building>"` (MCP `project_start`), which asks about the project and
  chooses its stacks in the plan; on a terminal, `paja init --new <name>` without `--stack` runs the same interview.
  `paja init --new <name> --stack <stack>` still makes a project straight away.

- **New project is Mestari's planning interview.** Paja Desk's New project, and `paja project start|answer|show` (MCP
  `project_start`, `project_answer`, `project_show`), take what you are building, a spec file, or both, then Mestari
  asks rounds of product and intent questions, each with its recommended answer, settles what the spec already answers,
  and ends with a plan of three to eight issues in build order and its technical choices. Review the plan, send it back
  with a note or make the project (`paja project make`, MCP `project_make`); New project reopens at the step the log
  records. The interview runs on the new `interview` model role (opus unless you choose another), with no tools.

- **Connect to GitHub files the plan's first issues.** `paja init --connect` on a project the interview made files
  the plan's issues in build order, each with the work label and a `Depends on #N` line naming the real issue
  numbers. A second connect after a failure files only what is missing. `--json` and the MCP tool `init` gain
  `issues`.

- **A new project can be made from several stacks.** `paja init --new --stack` and Desk's Another stack take names
  separated by commas; `--json` keeps `stack` (the names joined) and adds `stacks`.

- **New projects use the `factory` work label.** A project New project or `paja init --new` makes now gets the same
  default labels (`factory`, `factory-follow-up`) as every other way of setting a repository up, instead of `paja`.
  Existing repositories keep the labels their `.paja/labels` names.

- **Huolto runs each axis at most once a week.** A landed fix for one of its proposals no longer makes the axis due
  at once; it waits for the weekly run, where it still waives the ten-landings minimum.

- **New project shows that Mestari is working.** While a step runs, the pressed button gives its place to a spinner
  and a notification says what Mestari is doing and for how long.

- **A dialog no longer closes when a text selection ends outside it.** Every Desk dialog closes on its overlay only
  when both the press and the release fall outside it.

- **Desk's header counts workers on an item** (`0/2 working`), not workers that are up. Reviewer verdicts and other
  states show through the status indicator, and labels are in sentence case.

- **A project made without GitHub waits under Repositories.** Closing New project after Make project without connecting
  no longer loses track of the project: Paja Desk's Repositories lists it, marked Not on GitHub, with Connect to GitHub,
  which fills in Add a repository so Add connects it and files the plan's first issues. One connected whose add failed
  is listed as Not added, with Add to Repositories. `paja project unconnected` and
  the MCP tool `project_unconnected` list the same projects.

- **Review plan lists the plan's Technologies.** Every technology Mestari's plan uses (languages, database, libraries,
  test tools, hosting) is listed under Technologies, also in `docs/plan.md`; the languages the skeleton is made from
  stay internal, and Create names the skeleton. The plan's JSON gains `technologies`.

- **A generated project's toolchain downloads from hosts the sandbox allows.** The sandbox's network blocks most
  project websites, such as `go.dev`, so a setup script that asked one for the latest release failed with 403; the
  init agent now downloads from registries, code hosts and download hosts only, with a pinned version.

- **A generated project gets its toolchain in the sandbox.** Making a new project on a stack with no built-in skeleton
  (Go, say) failed in a sandbox, which held Rust only: its checks ended with `go: not found`. The init agent now also
  writes the script that installs the stack's programs; Paja sets up the sandbox with it before the skeleton is written
  and checked, and commits it as the project's `.paja/setup`, so later runs have the same tools. Every command in a
  sandbox now has `~/.local/bin` on `PATH`, where such a script links what it installs. When Make project fails, Paja
  empties the folder it wrote in, so you can press Make project again.

- **The interview asks your preference for each part of the project.** Mestari works out the parts a new project
  needs (where its data is kept, a backend API, a frontend, how it runs) and asks for each whether you prefer a
  technology, recommending its own choice and saying why it is a mainstream one; your spec answers it where it can.
  Questions can have the kind `preference`. Mestari weighs each dependency in the plan and says what it saves,
  rather than reaching for little-known libraries.

- **Make project no longer fails on a stack name with brackets or commas.** The plan's stacks are made usable names
  when the project is made, and the plan names at most four, the languages and frameworks only.

## 0.7.0

- **Huolto checks the whole codebase along the axes you choose.** A repository can declare in `.paja/huolto`, on its
  default branch, each thing it wants checked as an axis: the paths it covers, where its standard lives (a file, or one
  section of it) and how it is measured. `paja huolto [--axis <slug>]` (MCP `huolto`) runs one axis, or every axis
  that is due; without the file, one built-in `design` axis does what `paja survey` did. Each axis is due on its own,
  a week after its last run with ten landings that touched its paths, and an idle `paja run --every` or pool runs the
  first due one. Issues it files are titled `Huolto: <title>`; an open `Survey:` issue still counts as filed.

- **Breaking: `paja survey --json` and the MCP tool `survey` return Huolto's JSON.** They still run the `design` axis,
  but the answer lists `proposals` (`kind`, `title`, `why`, `spec`, `problems`, `issue`) in place of `findings`
  (`rule`, `title`, `paths`, `evidence`, `cost`, `spec`, `issue`), with the run's `measure` and its `new`, `seen` and
  `gone` counts. A script that read `findings` reads `proposals` instead.

- **Huolto remembers what it found.** Each run records every problem it finds, one per place, then a second, fresh
  agent compares the list with the problems already open: new, the same as before, or gone. `paja huolto status`
  (MCP `huolto_status`) shows each axis's open problems and its measure over its runs, and `paja huolto close <id>
  --note <why>` (MCP `huolto_close`) closes one by hand. The compare step runs on the new `huolto-compare` model role,
  which follows `survey` unless set.

- **Huolto proposes work that cites the problems it fixes.** Each proposal is a fix, a change to the guidance that
  keeps causing a kind of problem, a check that catches that kind automatically, or a question for you. Add the work
  label to accept one; close it to decline. Each issue opens with `## Why`, in plain words: the problem found, the
  files that show it, what it can cause and what fixing it gains; then the spec, its kind and the problems it answers.
  When accepted work lands, that axis is due again at once (the next idle `paja run --every` or `paja huolto` runs it)
  and checks the problems it answered are gone; one that is still there is marked regressed and shown first.

- **Huolto traces a problem to the change that brought it in.** Where a problem has a line, Paja finds the commit
  that added it and, when Paja landed that commit, the run and pull request. `paja huolto status --json` shows both,
  and proposals lean toward preventing a kind of problem that keeps getting past review.

- **Paja Desk has a Huolto page.** For the selected repository it shows each axis with its last run, its measure and
  trend, and its open, regressed and proposed problems; select one to see its problems in a table. Run now runs the
  axis, and Close closes a problem with a note.

- **A renamed repository carries over to its new name.** When a repository is renamed or transferred on GitHub, the
  next sync records the rename, and its items, runs, spend, checkout and model choices show under the new name. `paja
  repo remove <owner/name>` (MCP `repo_remove`, Desk's Remove on the Repositories page) takes a stale repository and its
  items out of every list until work names it again.

- **Paja Desk's Repositories page shows one row per repository.** Each row has the repository's state (running,
  stopping, failed or stopped), its actions and its checkout folder. The last Check's details and the run's log are
  folded, closed unless a Check failed.

- **Paja Desk's header shows how long the running pool has run**, as in `running for 3h 12m · 2/2 workers up`.

- **Paja Desk keeps your place when it refreshes.** An opened fold such as "show the raw question", selected text,
  the Run record tab, the scroll of board columns and stations, and the focus all stay as they were across the
  two-second refresh. Before, each refresh closed, cleared or reset them.

- **A long Jono station scrolls inside its own tile** on the Factory page, instead of drawing its items over the
  other stations.

- **`paja init` writes a stronger default model lineup.** A new repository's `.paja/models` runs build, fix, review,
  review-2, plan, arbiter, spec and survey on opus, and re-review and triage on sonnet, all at default effort. Before,
  build and fix ran on sonnet, re-review and review-2 on sonnet at medium effort, review and the arbiter (which follows
  review) on opus, and triage, plan, spec and survey on the account's default model. This spends more usage per item.
  Repositories already set up keep their file and the models chosen in Settings; for a smaller plan, see
  `docs/usage-models.example`.

- **Technical questions never reach you.** When the arbiter answers an escalation but Mestari can't let the answer
  stand (the arbiter already answered that question once or the item three times, or a second arbiter couldn't read
  the answer), the item is now set waiting with a note naming the question, the arbiter's answer and why, instead of
  asking you. Only product and intent questions, and the arbiter's own "ask the person" verdicts, come to you. `paja
  run --json` reports such an item with `outcome: waiting`; `paja work set N queued` sends it on.

- **Vasara says which files the checks changed.** When running the checks leaves the worktree changed, the failure
  now lists what `git status` shows (up to 20 lines) and says that a tracked file a check regenerates has to be
  committed as the check writes it. Before, it only said that something changed, and a builder could spend rounds
  and questions guessing which file it was.

- **Upgrading from Paja Desk no longer asks for a restart.** The 0.6.1 installer asked to reboot when something was
  left in Paja Desk's old folder, such as a `paja.exe` still running for Claude Code or a file another program put
  there. That folder is already off `PATH`, so nothing needs the restart: what's left is still removed at the next one,
  but the installer no longer asks. Choosing "I want to manually reboot later" on 0.6.1's prompt is safe.

## 0.6.1

- **Start sets up a repository Paja isn't set up for.** Pressing Start in Paja Desk (or `paja run`) on a repository
  with no `.paja/checks` on its default branch now opens `paja init`'s pull request (or takes up the open one), waits
  for its CI for at most an hour, merges it and goes on to the run. It merges only a pull request that changes nothing
  but `.paja/`, `CLAUDE.md` and `.github/workflows/paja.yml`, whose head is the commit it pushed and whose
  `.paja/checks` has a command. `paja run --check` reports such a repository as one warning, "Paja isn't set up for
  this repository yet", and Desk shows "Setting Paja up first". A leftover `paja/init` branch with no open pull
  request is replaced instead of failing the push.

- **The installed app is called Paja.** The installer, the Start menu entry, Windows' list of installed apps and the
  Linux desktop entry now say "Paja", not "Paja Desk", and the release's installers are `paja_<version>_x64-setup.exe`,
  `paja_<version>_amd64.deb` and `paja_<version>_amd64.AppImage`. On Windows it installs in `%LOCALAPPDATA%\Paja`;
  installing over Paja Desk asks first, then closes and uninstalls it and takes its folder off `PATH`, so you're left
  with one app and one `paja` on `PATH`, and Desk keeps its data (if that uninstall fails, the installer stops and asks
  you to uninstall Paja Desk yourself). On Linux the `paja` package replaces `paja-desk`.

- **Kaava reads clearly in Paja Desk.** The row of file-name tags under the factory's stations is gone. Kaava now has
  its own region at the bottom of the Factory page, below the fold: it says why it is there, groups its files by what
  they do (what agents are told, what a change must pass, how work comes in and goes out), writes each as a count in
  plain words ("71 high-risk paths: two reviewers", "11 paths that wait for you") with the file's name beside it, lists
  the model each agent runs on, and, for the files a repository doesn't have, says what Paja's defaults set and what
  there is none of.
- **Each repository gets its own sandbox.** Paja used one `sbx` sandbox, `paja`, for every repository, but a
  sandbox's folders are fixed when it is made, so a second repository's runs and `paja init` stopped with "the sandbox
  `paja` exists but ... is not mounted in it" (and `paja init` then fell back to a table that missed checks in
  subfolders). Now each repository gets `paja-<folder>-<hash>`; the existing `paja` sandbox stays in use for the
  repository it was made for. A new sandbox is signed in already when Claude's sign-in is stored with `sbx secret set
  anthropic`.
- **Start sees what you merged on GitHub.** `paja run --check`, which Paja Desk's Start runs first, now fetches the
  default branch before reading `.paja/` from it. It used to read the copy from the last fetch, so after merging
  `paja init`'s pull request on GitHub, Start still said ".paja/checks is missing on origin/main".

## 0.6.0

- **Paja Desk has a new look and layout.** Desk now follows one design system, with its own typeface and a dark grey
  theme bundled in the app. The window is a header (the product name, the repository switcher, the pool state and the
  run button), a left navigation (Board, Factory, Runs, Events, Repositories and Settings, where Repositories and
  Settings are now pages, not dialogs), the page, and a side panel you can fold. Board and Factory open with figure
  tiles: Needs you, Running, Ready, Landed today and today's spend. Every state reads the same everywhere, with a
  colour, an icon and a word; cards are tiles, and workers, runs and events are tables. Buttons say what they do, and
  Stop now asks once before it cuts a run off. Dialogs keep focus inside and close with Escape, form fields say what
  is wrong where it is wrong, and results appear as short notices. After you ask a run to stop, Desk shows it as
  stopping until the run ends, even after a reload.

- **Start a new project from Paja Desk.** Repositories has a New project button: describe the project, pick a
  recommended stack (or type your own) and Desk makes a local git project with Paja set up, showing each stage as it
  goes. Its result has **Connect to GitHub**: give it an empty repository you created and Desk connects the project,
  adds and selects it, and lets you file a first issue (typed, pasted or read from a `.md` file). `paja init --new`
  prints a progress line for each stage too.

- **Paja's design rules stay inside Paja.** `paja init` no longer writes the ten design rules or a list of rules
  for agents into your project's `CLAUDE.md`: Paja gives them to its builder, reviewers, spec writer and surveyor in
  their prompts, and any design rules your own `CLAUDE.md` has add to them. The "Working with Paja" section now only
  says how Paja works in the repository and lists its checks. A new `CLAUDE.md` is titled with your checkout's name
  instead of the name of Paja's temporary folder. On a repository an older `paja init` set up, `paja init --force`
  takes those rules back out of the section and leaves the rest of your `CLAUDE.md` as it is.

- **Paja no longer creates GitHub repositories.** `paja init --new` now makes a local git project in a new folder and
  commits the walking skeleton on `main`; nothing reaches GitHub. Create an empty repository there yourself (no README,
  licence or `.gitignore`), under any account, private or public, then run `paja init --connect <owner>/<name>` (or its
  URL) in the project: it sets `origin`, pushes the first commit and creates the work labels. `--public` and
  `--private` are gone, and `--new`'s JSON no longer has `repo`, `url`, `private` or `labels_created`. In Paja Desk,
  New project makes the local project and its result has **Connect to GitHub**; Repositories' **Add** takes an
  optional **GitHub repository** to connect a local project before adding it. The MCP tool `init` takes `connect`.

- **A new app icon.** Paja Desk's icon is now an anvil with a spark.

- **Newly labelled issues are picked up at once.** Jono used to miss an older issue you had just given the work label
  until GitHub's search caught up; it now reads the labelled issues from a listing that is always current.

- **Agents settle technical escalations.** Questions about tests, checks, CI or guard files no longer stop and wait
  for you: Mestari's arbiter answers them, and where its answer may change a test or a check a second arbiter reads it
  first and keeps it, improves it or, only when the question is really yours, asks you. You're asked about intent,
  scope, secrets, actions outside the repository and your preferences, about an item that keeps escalating, and, as
  before, about a change to the safety boundary at its merge.

- **Paja Desk's new name on screen.** The app's header now reads "Paja - Software Factory" and its window is titled
  "Paja"; its close dialog, Stop now confirmation, About line, run lines and errors say "Paja" too. The installer,
  its shortcuts and the install folder keep the Paja Desk name, so upgrading replaces the installed app as before.

- **The survey files its findings as issues.** `paja survey`, by hand or in the weekly idle run, now files each
  finding as a GitHub issue titled `Survey: <title>` with no label, so it shows up as a survey finding but nothing
  builds it until you add the work label; close the ones you don't want. A finding an open `Survey:` issue already
  has isn't filed again (a closed one may be, if a later survey finds it again), and Posti tells you how many issues
  a survey filed.

- **Clearer wording for unattended runs without a sandbox.** Paja Desk's Settings now call `unattended-host`
  "Unattended runs without a sandbox", and its help says when it matters, which runs are unattended and what refuse
  and allow do. The error an unattended run gives without a sandbox, and `paja run --check`, use the same words.

## 0.5.0

- **No more macOS builds.** Releases ship `paja` and Paja Desk for Windows and Linux only; the macOS archives and
  dmg installers are gone, and the docs no longer cover macOS.
- **Begun work goes first.** Paja now takes an item a run already worked on (one your answer requeued, often with a
  reviewed pull request waiting) before items no run has touched, so it lands before other changes move `main` under
  it and its pull request gathers merge conflicts. Work items still go before follow-ups. `paja work list` shows the
  same order.
- **A labelled issue is work only when its author can write to the repository.** If you label issues opened by outside
  accounts today, Paja now skips them (and closes ones already queued) and tells you once per issue: run `paja work
  draft --from <number>` and file the spec it drafts. `authors = anyone` in `.paja/queue` turns the check off, for a
  private repository whose every reader is trusted.
- **Unattended runs without a sandbox now need your say-so.** A run that asks nobody before it starts (`paja run
  --every`, `--workers`, `--yes`, `--stop-on-stdin`, one without a terminal, or one Paja Desk starts) no longer falls
  back to your machine silently when Docker Sandboxes (`sbx`) isn't installed or `PAJA_SBX=off`: it stops before
  claiming anything, and a loop or pool ends, with an error naming both fixes. Install `sbx`, or allow it with the new
  setting `paja settings set unattended-host allow` (in Paja Desk: Settings). **If you run a loop or pool on the host
  today, your next one stops with this error until you choose.** A single run on a terminal still asks "Go ahead?" as
  before. `paja run --check` says which applies, and each `run.started` records `unattended: true` for a run nobody
  confirmed.
- Lanes are now **workers** and runners are now **factories**, everywhere you read them. One factory (one Paja home)
  works the queue, and it has one or more workers. Renamed: `paja pool lanes [N]` is `paja pool workers [N]`; the MCP
  tool `pool_lanes` (argument `lanes`) is `pool_workers` (argument `workers`); JSON keys `lanes`, `lane` and `runner`
  are `workers`, `worker` and `factory` (`paja pool status`, `workers`, `board`, `run --every` lines, `work show`'s
  `claim`); the board's `runners` is `workers`; events `pool.lanes`, `pool.lane` and `runner.created` are
  `pool.workers`, `pool.worker` and `factory.created`, with `lanes`, `lane` and `runner` keys now `workers`, `worker`
  and `factory`. Kept for this release only, so scripts, agents and older Desk builds keep working: the `pool lanes`
  command (hidden), the `pool_lanes` tool (deprecated), and every old JSON key printed beside the new one with the same
  value. Values changed too and have no old copy: `paja work record`'s failure `kind` is `"worker"`, not `"lane"`.
  The hidden `paja run --lane` flag still works as an alias of `--worker`. Older logs replay unchanged: old event names and keys are read as the new ones, and never rewritten.
  Claim comments on GitHub still read `Claimed by runner <id> ...` so homes on older releases keep seeing them; both
  words are read. The next release switches to `Claimed by factory <id> ...` by flipping `CLAIM_WORD` in
  `crates/paja/src/jono.rs`, and drops the old keys, command and tool.
- Outside ideas become specs: `paja work draft --from <n>` (MCP `work_draft` with `from`) drafts a spec from open
  issue n. Its title and body reach the spec agent only as data, the draft links `#<n>` and credits its author, and
  your own words, if you give any, steer it. Nothing is filed until you file it. A missing or closed issue is refused
  before any agent runs.
- `CONTRIBUTING.md` and issue forms for ideas, specs and harness improvements: Paja takes outside contributions as
  these rather than code, and an outside issue never becomes work until the maintainer files the spec.
- **Changes to the safety boundary wait for you.** `.paja/boundary` on the default branch lists the files that set what
  an agent may do. An approved change that touches one is pushed, its pull request opened and CI waited for, and then
  Paja asks you (reason `boundary`, never the arbiter) instead of merging. `paja work answer <n> approve` lands the
  held commit on the next run without building or reviewing it again; any other answer sends it back to the builder.
  `paja run --check` fails a boundary entry that `.paja/high-risk` doesn't cover, and `paja kaava` shows the list.
- **Only accounts that can write to the repository can claim work.** A claim comment by anyone else, or by a deleted
  account, is ignored, so on a public repository nobody outside can block items with fake claims.
- **The hook protects your project's own check configuration.** `.paja/protected` on the default branch names the
  files that configure the checks (one per line); agents can never write them, beside the built-in `.git`, `.github`,
  `.claude` and `.gitattributes`. `paja init` writes it, `paja run --check` warns about names `.paja/high-risk`
  doesn't cover, and `paja kaava` shows it.
- **Fewer questions about CI and merge conflicts.** Paja now waits up to 30 minutes (or `.paja/ci`'s shorter `wait`)
  for a pull request's CI checks to appear, and looks meanwhile whether `main` moved on in a way the change conflicts
  with. CI that is late or still going at the turn to land waits again, up to three times, before Paja asks you, with
  "wait and land" recommended. A merge conflict with the default branch adds a round (up to three) instead of using
  up one of the five. The arbiter may now answer when a change only adds paths to `.paja/high-risk`.
- **Design rules.** Paja now holds code to a shape, not only to its tests:
  - Vasara checks `.paja/structure` on the default branch: `file-lines <most lines> <glob>...` budgets and
    `forbid <glob> [!<glob>...] <regex> -- <fix>` rules (with `skip-from <regex>`), judged as a ratchet, so only a
    change that makes things worse fails. `paja structure` runs the check on a checkout.
  - Reviewers block a change that breaks a design rule from `CLAUDE.md` (or a short built-in floor), naming the rule,
    the place and the fix. The builder decides where a change belongs before writing it, and drafted specs gain a
    `## Design` section.
  - `paja init` writes `.paja/structure` for the stacks it finds (loose file budgets and a rule against each
    lint-suppression comment), adds the ten design rules to its `CLAUDE.md` section, and gives `--new` skeletons
    their linter's limits; `--force` on an older setup adds only the missing parts. `paja run --check` warns when
    the default branch has no `.paja/structure`.
  - `paja survey` (MCP `survey`, new `survey` role) reads the whole default branch and drafts at most three refactor
    specs for you to file; nothing is filed for you. An idle loop or pool runs it once a week when ten changes have
    landed since the last one; `survey = off` in `.paja/queue` turns that off.
- **Reviews hand the fixer a fix plan**, one numbered step per finding (what, where, the fix and how to check it), so
  fix rounds settle the findings more reliably.
- **Every item's run record is public by default.** `paja work record <n>` (MCP `work_record`) rebuilds how an item
  was built from the event log: spec, plan, rounds, checks, reviews, spend, escalations and landing. Mestari posts it,
  redacted, as one comment on the item's pull request (or its issue before there is one) and keeps it up to date.
  `.paja/open` sets how much of each agent session is published: `sessions = summary` (the default: each step's own
  account in the record), `full` (also a redacted transcript per step on the `paja-records` branch) or `off`;
  `record = off` stops the comment.
- **`paja run --check` warns** when the default branch or the release (`v*`) tags aren't protected on GitHub.
- **On Linux without Docker, Vasara's checks run in a `bwrap` sandbox** when `bwrap` is installed.
- **Pool:** items run side by side unless their plans name the same files (two high-risk items no longer hold each
  other back), and a running worker holds every file its change has touched so far. A paused pool checks the usage
  window again and goes on after an early reset. A running agent's tokens and cost show live in the workers and Spend.
- **Paja Desk:** a board view (`paja pool board`, MCP `pool_board`) with each item as a card in the column of its
  state (backlog, ready, needs you, running, done), its stages and spend, and a top bar, navigation and side panel;
  Desk opens on it. An item's detail has a read-only **Run record** section.
  Buttons show they were pressed and stay busy while they work. **New work** closes after filing and says what was
  filed. Settings keeps Save and Close in view and closes after a save. The factory box is capped, and you can drag the
  borders between the factory, workers and next boxes (double-click to reset).
- Inside, Paja's core is reshaped along its own design rules (typed events, a `Forge`, `Sandbox`, `Agent` and `Vcs`
  interface, a side-effect-free round loop) with no change in behaviour beyond the notes above.

## 0.4.1

- Specs before filing: Paja Desk's **New work** has **Write spec**. Say in a few words what you want, and an agent on
  the new `spec` role reads the default branch and drafts the issue (goal, what to do, out of scope, a done-when
  checklist, assumptions, a `Touches:` line, your words quoted last) for you to edit before you file it. From a
  terminal: `paja work draft "<what you want>"` (MCP `work_draft`), then `paja work file`. Nothing is filed until you
  file it. `spec` can be given a model in `.paja/models` and Desk's Settings like any other role.
- Usage limits: a pool whose usage window is used up now pauses until the window resets, instead of admitting the
  same item again every few seconds while nothing ran. `paja pool status` (MCP `pool_status`) has `paused` with until
  when and why, queued items say they wait for the reset, and Paja Desk shows **Pool: paused** with a line naming the
  window and when it resets. Changing `session-limit` or `weekly-limit` in Settings releases it (a limit Claude Code
  itself reports still waits for its reset).
- Failed runs say why: when a worker's run ends on an error, the error is kept in the event log. `paja pool status`
  gives a held-back item's reason as the error and what to do (`paja run --check`, then stop and start the pool), and
  Paja Desk's events show a `failed` line with the error. An item whose planning failed reads "its files are unknown,
  so it runs alone" instead of "no files named".
- Labels: Paja creates a missing label (such as `factory-claimed`) with newer `gh` too, which words the error
  differently. Before, every run on a repository without the label failed at the claim.
- A long `CLAUDE.md` (over about 30,000 characters with the rest of the command line) no longer stops every agent:
  Mestari hands it to Claude Code in a file (`--append-system-prompt-file`) that it removes when the session ends. A
  session whose file changed while it ran is not trusted and its work is discarded.

## 0.4.0

- Models per repository: Paja Desk's Settings has **Models for** the chosen repository, and `paja settings model
  <role> <model> [--effort <effort>]` (`--reset`; `paja settings models` lists them; MCP tools `models` and
  `models_set`) chooses the model an agent role (every role but `init`) runs on there, over its line in
  `.paja/models`. The choices are kept in Paja's home, out of reach of the change under review, and the Kaava line
  marks a role chosen this way `(settings)`.
  In Desk each role's model is picked from a dropdown: the `.paja/models` line (shown with what it gives the role) or
  one of the models Paja offers.
- Paja's own `.paja/models` runs the roles that decide on strong models: build, review, review-2 and the arbiter on
  opus, plan, triage, fix and the re-review on sonnet, and init on haiku. It also states the usage-window
  shares (`window 90`, `window weekly 95`). `docs/usage.md` and `docs/usage-models.example` describe the lineup.
- Usage limits: Paja reads the reset time from the rejected usage window Claude Code reports, since current Claude
  Code's limit message ("resets 3pm") no longer carries it, so a run stopped at a limit waits until the window resets
  instead of recording no reset time. A reset time Claude Code gives that has already passed counts as none, so a
  second such stop parks the item; before, every following run retried at once without end.
- Windows: Paja Desk no longer opens a console window for programs Paja starts (git, `sbx` and the rest), for example
  when you ask Mestari from the talk box.
- Mestari starts fewer git processes per step and waits less between steps, so each round spends less time on its own
  bookkeeping, most noticeably on Windows.
- `paja doctor` is now `paja run --check`: Mestari asks each part whether a run can start, starting nothing. Every check
  names its part (`Paja`, `Jono`, `Ahjo`, `Mestari` or `Vasara`, the JSON's new `part`) and the report lists them part
  by part. `paja doctor` still works as the old name. The MCP tool is `run_check` (`doctor` still answers, for older
  plugin skills), the plugin's skill is `/paja:check` (was `/paja:doctor`), and Paja Desk's **Check** shows each check's
  part.
- Settings: Paja Desk has a **Settings** dialog (`s`), and `paja settings` (`set <key> <value>`, `reset <key>`; MCP
  tools `settings` and `settings_set`) shows and changes the same settings, so setting Paja up no longer takes
  environment variables or file edits. They are the machine's, for every repository: `session-limit` (default 90%)
  and `weekly-limit` (default 95%), the usage windows' shares from which no new build starts, which win over
  `.paja/models`' `window` lines when set; `check-every`, how often a run Desk keeps going checks for work (default 5
  minutes); `notifications` (`auto`, `desktop` or `off`), so runs Desk starts can show desktop notifications; and
  `push-url`, where notices go for your phone. `PAJA_NOTIFIER` and `PAJA_NOTIFY` still win when set.
- The arbiter can settle up to three escalations on one item, one per new question, instead of only the first. The
  same question twice, a fourth question, and anything about weakening a check still reach the person.
- Sandbox: a check whose tests run `git clone` or `git init` from inside the worktree, or run git in a repository they
  made there, works in the Docker sandbox (on Windows, where the git shim is used); the shim used to aim them at the
  worktree's own repository. Checks no longer print git's graft-file hint on every git command, so a failing check's
  output shows the failing test.
- A builder that hides files behind `git update-index --assume-unchanged` or `--skip-worktree` gets the round back at
  once (verdict `index_flags`), naming the files, since their uncommitted edits never reach the checks. In a sparse
  checkout, a file a check writes outside the cone is removed again, and a change touching files outside the cone is
  warned about on stderr and in the round's `checks` step (`outside_cone`).
- A `core.attributesFile` that names one of git's configuration files stops the run with a message saying to point it
  at a file of its own. Tamper stops show fewer values: only settings known to hold plain flags and numbers, and
  subsections only in `extensions`, `gc`, `index` and `feature` (`remote.(hidden).url`); a long list ends with "and N
  more".
- `paja tamper-checked` (MCP `tamper_checked`) clears a tamper stop without starting a run, as `paja run
  --tamper-checked` does before it runs. It says `was_locked: false`, and records nothing, when no stop held the
  repository.
- GitGuard also lists git's configuration files and includes from the main checkout, so an include that is active only
  there (`includeIf.onbranch:main`), the files it includes, and the hooks directory and attributes file it sets are
  watched too, as are the includes inside an included file whose condition holds nowhere yet. A `core.hooksPath` or
  `core.attributesFile` that git can't expand (`~nosuchuser/x`) now stops the run, as such an include already did.
- `evals/grep-ignores.py` checks, with real Claude Code, that its `Grep` skips what git ignores and reads
  `RIPGREP_CONFIG_PATH`, which the deny-list hook's Grep skip relies on.

## 0.3.0

- Breaking: a `.paja/labels` whose `follow-up` or `needs-answer` label is the work label plus `-claimed` or `-waiting`
  is refused, since Paja puts those on its own issues; give them other labels.
- Usage pacing is proportionate: Paja no longer stops building on Claude Code's first warning about the weekly
  window. The session (five-hour) window holds builds back from 90% used and a weekly window from 95%
  (`window <percent>` and the new `window weekly <percent>` in `.paja/models`), each until its own reset. A pause an
  older Paja recorded on a warning no longer blocks `paja run`: the next build is judged again by the new rule.
  Install this Paja on every runner before adding a `window weekly` line to `.paja/models`: an older one rejects it.
  A changed share applies from the next hold: one already recorded lasts until its window resets.
- Windows: Paja Desk's Start no longer refuses the default home folder (`%USERPROFILE%\.paja`). `paja doctor` accepts
  a home that, like any folder in your profile, lets in only you, SYSTEM and Administrators, and when it does refuse a
  home its fix names your account by its SID, so the `icacls` commands run as given in PowerShell and in cmd.
- Talk an escalation through with Mestari before you answer: `paja work discuss N "..."`, the MCP tool `work_discuss`,
  or the talk box in Paja Desk's needs you. Mestari replies from the item, its rounds and its change, and turns a
  direction into the answer for you to confirm (Desk: "Use this answer"). Each message is one short read-only agent
  call with its cost shown; the talk is kept on the item (`talk`) until it is answered.
- Escalations go through Mestari's arbiter first, CI problems at landing too (a usage limit and merge or
  repository-setting problems go straight to you), and every one reaches you with a brief: what the item is, what
  happened, the decision, and up to four options with one recommended. `paja work show` prints it, `work_list` and
  `work_show` carry it as `brief`, and Paja Desk's needs you shows it with a Choose button per option.
- Paja Desk shows the factory: a station per part (Jono, Ahjo, Mestari, Vasara, Posti and what landed in the last 24
  hours) with the items each holds now, a Kaava line with the rules every agent works from, and which part holds each
  lane and event. `paja kaava` prints that Kaava summary, and `paja pool status` lists the repository's environments and
  how many items landed in the last 24 hours, and marks each waiting item `outside` (set waiting) or `ready` (waits only
  for a free lane). A lane in a re-review after a fix is now in stage `review`, not `build`.
- `paja work set N waiting --note "<what it waits for>"` (and `work_set`) parks an item on something outside the
  factory: nobody is asked, no run takes it, the issue gets the `<work>-waiting` label, and Paja Desk lists it in its
  next box with what it waits for, never under needs you. `paja work set N queued` queues it again.
- An issue Paja landed and someone reopened before the next sync is queued again: the sync asks GitHub's issue events
  whether it was reopened since the landing, instead of keeping it landed while its issue stays open.
- A sync frees a closed, parked item's environment whose worktree git already removed but couldn't empty (a build
  output held open on Windows), instead of keeping it with "git couldn't read the HEAD" on every sync; `paja env
  remove` deletes such a folder without `--force`. Only a folder with nothing but ignored files left goes this way.
- Vasara's checks in the sandbox no longer hang when the tests start Paja's sandbox wrapper again (Paja's own smoke
  tests do): the inner wrapper found the git shim instead of the real git, and the shim ran itself forever.
- Paja Desk has a dark, framed, monospace screen with each lane as a table row, and a matching dark icon. Its Start runs
  the `paja` it found instead of Desk itself, so the deny-list hook check no longer opens a new Desk window and fails,
  and on Windows no check, shell or git it starts opens a console window. The Held tab is now Needs you, with what it
  means and what to do, and each item shows the start of its question.
- A `usage_limit` round keeps Claude Code's failed result as Paja read it (`claude_result`) and Paja's error text
  (`claude_error`) in the event log, and an error round from a Claude Code failure Paja doesn't recognise keeps
  `claude_result` too, so a real limit hit can be read back later.

## 0.2.0

- Breaking: a push URL (`PAJA_NOTIFY` or `.paja/notify`) must be `https://`; plain `http://` now works only for this
  machine (`localhost`, `127.x.x.x` or `[::1]`).
- Agents run in Docker Sandboxes by default when `sbx` is installed: Paja finds it on `PATH`, checks it works, and stops
  the step with the fix when it doesn't, never falling back to the host. `PAJA_SBX=off` runs agents on the host. `paja
  doctor`, the first progress line and `run.started` say which backend a run uses and why.
- A sandboxed agent no longer hangs when it exits before reading all of its prompt, and two calls at once in one `paja
  mcp` never share or lose each other's sandbox.
- Waiting for CI has a limit: 120 minutes by default, or `wait <minutes>` in `.paja/ci`. CI still going at the limit
  escalates the item instead of holding every other landing, and `stop now` ends the wait at once.
- Changes waiting to land take the turn in the order they began to wait, and a run resumed after its review approved
  lands without being reviewed again.
- Landing is sturdier: a failed CI check still goes back to the builder, but of other CI problems only checks that never
  started because main moved are retried; a `gh` error, a cancelled check or a merge that conflicts at landing
  escalates, a failed merge is explained from GitHub's own answer, and the default branch is taken from GitHub before
  `origin/HEAD`.
- Usage pacing reads the usage window Claude Code really reports, and `paja doctor` warns when no recent step reported
  one. A pass that pauses because the usage window is nearly used no longer checks GitHub for a CI workflow first.
- An arbiter agent (the `arbiter` role in `.paja/models`) settles an escalation the issue, the code or `CLAUDE.md`
  already answers before it reaches you, and otherwise asks you one question with options and a recommendation. `paja
  work show` and Paja Desk say `answered by arbiter`, and `paja work answer` overrides it.
- An arbiter answer that may weaken a check, or that comes with a change to `.paja/checks`, `.paja/high-risk`,
  `.paja/models`, `.paja/commands`, the deny-list hook or `.github/workflows/`, always comes to you instead, and a
  reviewer's closing "it doesn't weaken any check" no longer sends it to you.
- `paja run --workers` plans the next items while every lane is busy, keeps a plan across pool runs until the item's
  title or text changes, and ends its planners' agents however the pool stops.
- `paja work sync` (and so `paja run`) frees the environment of a parked item whose issue was closed, keeping its
  branch, and `paja doctor` names every environment left over from a closed item, with the `paja env remove` that frees
  it. An item from before environments carried the repository's name has its old `work-<n>` environment freed the same
  way, and its `paja/work-<n>` branch carried over when it runs again.
- Paja Desk opens on the lanes: a card per lane with a + to add one and a - on each, a side panel with what is next,
  held and out, an activity strip and every everyday action at hand. Pool status carries what it needs (each lane's
  round, time on the lane and tokens, and the latest items out with their outcome). Stopping a run from Desk ends its
  agents and checks too, and closing says what it waits for.
- `paja init` detects the project with an agent (the `init` role): any language, monorepos and workspaces (their check
  lines run end to end), toolchain versions and services. It keeps only what files on the default branch back up, and
  reads the repository's text, `CLAUDE.md` included, as data, not instructions. `--no-agent`, a missing `claude` or an
  unusable answer falls back to the built-in table.
- `paja init --new` takes any stack: for one with no built-in skeleton an agent writes it, running only the stack's own
  build, format, lint and test programs, and nothing is pushed unless its checks pass. Without `--stack`, on a terminal,
  it asks what you are building and recommends one to three stacks; `paja init --recommend` (MCP `init_recommend`)
  prints the recommendations and creates nothing.
- `paja --version` built inside some other git repository (a `cargo install` under a home directory that is one) says
  `unknown` instead of naming that repository's commit, and a build without a reflog no longer rebuilds every time.
- Review findings are fixed in the change that drew them (at most five rounds, up from three) instead of being filed as
  follow-up issues; what is left at the round limit, or lies outside the change, is listed in the pull request.
- `paja usage` gives the 90th percentile of wall time per landed item in its summary line, next to the median.
- `paja doctor` quotes and escapes the role words it names as skipped in `.paja/models`, so a control character in the
  file never reaches the terminal.
- The events a run writes while it waits for and takes the turn to land are now `run.merging` and `run.landing`, since
  single runs write them as pool lanes do; logs with the old `pool.merging` and `pool.landing` still read the same.
- In the sandbox, cargo builds on the sandbox's own disk (`~/.cache/paja-target/`, one directory per working directory)
  instead of the mounted worktree's `target/`, which on Windows lost the compiler's files (`rust-lld: cannot open
  ...rcgu.o`) and failed every sandboxed check. When the sandbox starts, it removes the builds of removed worktrees that
  have sat unused for an hour. A check that reads build output finds it through `$CARGO_TARGET_DIR` or `cargo run`.
- Landing pushes against what GitHub actually has, not a stale local tracking ref: a branch GitHub deleted after an
  earlier landing no longer fails with `stale info`, and a branch someone else moved is never overwritten (the error
  says how to look at it). Each push is recorded as `run.pushed`.
- Smaller fixes: the Windows install steps check the archive against `SHA256SUMS`; Posti tells you when `.paja/models`
  names a role this Paja doesn't know; Paja Desk on Windows opens no console windows.

## 0.1.0

The first release: Paja for your own projects, on Windows, macOS and Linux. Start with `docs/quickstart.md`.

- Any language and many repositories. Each repository says how to check a change (`.paja/checks`), which programs
  agents may run (`.paja/commands`) and how to set up an environment (`.paja/setup`), all read from its default branch.
  Work items are kept per repository, and Paja lands through the repository's own default branch and merge method.
- `paja init` adds Paja's files to a project in one pull request (`--new` starts a new one), and `paja doctor` checks
  the machine and the repository, with the fix for each problem.
- Safe defaults: every agent runs in Claude Code's auto mode under Paja's deny-list hook, which fails closed. Docker
  Sandboxes are an optional extra layer (`PAJA_SBX`), and doctor warns when none is set. See `docs/safety.md`.
- Usage pacing: Paja starts no build when the usage window is nearly used up, pauses at a usage limit and picks up
  again after the reset. `paja usage` shows what each item, role and day spent, and `docs/usage.md` gives typical
  numbers and a smaller-plan `.paja/models`.
- Several runners can share one queue: a run claims its item on GitHub (a `<work label>-claimed` label and a claim
  comment, stale after 6 hours), and other runners skip it. `paja run --workers` runs several items at once on one
  machine.
- Review findings that don't block a change are filed together as one follow-up issue, and `paja triage` closes
  duplicate and already-fixed follow-ups.
- Posti tells you when a run needs you: a desktop notification, a program of your own, or a push URL.
- A Claude Code plugin (`/paja:init`, `/paja:doctor`, `/paja:status`, `/paja:answer`, `/paja:spec` and the MCP tools).
- Paja Desk starts and stops runs: add a repository by its checkout folder, check it with `paja doctor`, run one item
  or keep running, and stop after the step or at once. `paja run --stop-on-stdin` is how it stops them.
- Paja Desk follows a running item live: its round, current step and model, how long the step has run, what each
  finished step spent and the pull request. `paja work show` includes the same `run` for an active item, and a run
  that stopped shows as interrupted.
- Prebuilt `paja` binaries for Windows, macOS (Apple silicon and Intel) and Linux, attached to each GitHub release with
  a `SHA256SUMS` file.
- Paja Desk installers for Windows, macOS and Linux in each release, each with the matching `paja`; on Windows it goes
  on your `PATH`. Desk shows the `paja` it found and warns when its version differs.
- `paja --version` names the commit the binary was built from; with `--json` it prints `{"version", "commit"}`.
