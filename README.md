# Paja

**A software factory that turns GitHub issues into reviewed, landed pull requests.** You write what you want as an
issue. Paja's Claude Code agents plan it, build it, check it, review it and merge it, and they ask you only when a
decision is yours to make.

Paja (Finnish: *workshop, forge*) runs on your own machine, on Windows or Linux, against your own repository. It works
for a new project and for one you already have, and it builds itself: the issues labelled `paja` in this repository
are its own work queue.

**Where Paja is heading:** it is being refocused on Leima, the part that holds a repository's standard whichever agent
or person wrote the change, with the factory to be kept aside in `archive/` once a trial passes. The reasons and the
decisions are in the [charter](docs/design/leima.md).

![Paja Desk's board: work items in columns from backlog to done, two workers running, the spend and each worker's activity on the right](docs/images/desk-board.png)

## How it works

1. **You write an issue.** A few words are enough: Paja Desk's *New work* (or `paja work draft`) turns them into a
   spec with acceptance criteria for you to approve. Giving an issue the work label puts it in the queue.
2. **Paja plans and builds it.** Each item gets its own git worktree with its own ports, and a Claude Code agent
   writes the change there. Several workers can build different items at once, kept apart by the files each will touch.
3. **Checks and reviewers judge it.** Paja runs the repository's tests, linters and structure rules, then a reviewer
   agent that didn't write the change reads the diff cold against the spec. Risky changes get two reviewers who must
   agree. Findings go back to the builder until a round leaves nothing to fix.
4. **It lands.** With the checks green (and CI, where there is one) and the review passed, Paja merges the pull
   request and moves on to the next item.
5. **You're asked only for intent.** When a question is about what the product should do, Paja stops that item and
   asks you, with options and a recommendation. Technical questions it settles itself. A change to the files that set
   what agents may do (those `.paja/boundary` lists) also waits for your approval before it merges.

Every step is recorded in an append-only event log, and each item's pull request carries its run record: the steps,
the checks, the review rounds and what they found.

![Paja Desk's factory view: the queue, environments, builders, checks, questions for you and landed changes as stations, with the workers' table below](docs/images/desk-factory.png)

## Quick start

You need Git, the GitHub CLI (`gh`) and Claude Code, signed in. Then:

1. Install the Paja app (Paja Desk) from the [latest release](https://github.com/eppu-peltonen/paja/releases/latest)
   (`paja_<version>_x64-setup.exe` on Windows, the `.deb` on Linux). It also puts the `paja` command on your
   `PATH`.
2. In your repository's checkout, run `paja init`. It detects the stack and opens one pull request with Paja's files;
   merge it.
3. Write an issue with the work label (`factory`, unless `.paja/labels` names another), add the repository in Paja
   Desk and press **Start**.

The [quickstart](docs/quickstart.md) walks through each step, including the first run. Before that run, read
[what agents can do on your machine](docs/safety.md) and how to limit and undo it.

## From the command line

Everything Desk does is also a command, and every command takes `--json`:

```sh
paja run --check                 # check that a run can start, with the fix for each problem
paja work list                   # the queue, imported from issues with the work label
paja run --every 5               # build, check, review and land queued items; when idle, look again every 5 min
paja factory board               # every item in the column of its state
paja usage                       # what the runs spent against your Claude plan
```

To work with Paja from Claude Code (`/paja:init`, `/paja:check`, `/paja:status`, `/paja:answer`, `/paja:spec` and the
MCP tools), install the plugin:

```sh
claude plugin install paja --marketplace eppu-peltonen/paja
```

## Learn more

- [Setup](docs/setup.md): install a release or build from source, and start Paja on a queue.
- [Usage](docs/usage.md): what an item costs against your Claude plan, and how to lower it.
- [Design overview](docs/design/overview.md) and [architecture](docs/design/architecture.md): the principles and the
  parts. The parts have Finnish names from the smithy; the [glossary](docs/glossary.md) explains them.
- [How changes land](docs/design/landing.md): who decides, the risk tiers and when you are asked.
- [All docs](docs/index.md), and [CLAUDE.md](CLAUDE.md) for working on Paja itself.

## Contributing

Paja builds itself, so it takes ideas, specs and harness improvements rather than code; see
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

Paja is licensed under the [Apache License 2.0](LICENSE).
