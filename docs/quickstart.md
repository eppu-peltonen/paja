# Quickstart: Paja on your own project

This page takes you from nothing to a change Paja built and landed in your own repository. It needs about half an
hour, most of it waiting for the first run. Before the first run, read [`safety.md`](./safety.md): what the agents
can do on your machine, and how to limit and undo it.

## 1. Install

You need Git, the GitHub CLI (`gh`), Claude Code and the `paja` binary. [`setup.md`](./setup.md#install-a-release)
installs them from a release on Windows and Linux, checking each download against the release's `SHA256SUMS`, or
builds Paja from source. Paja Desk, the desktop app whose installer also carried `paja`, is archived: see
[`archive/docs/desk.md`](../archive/docs/desk.md). Check with:

```sh
paja --version
```

## 2. Sign in and check the machine

```sh
gh auth login
claude
paja run --check
```

`claude` asks you to sign in the first time; quit it once you are in. `paja run --check` starts nothing: it checks
Git, `gh`, `claude`, the deny-list hook and, inside a repository, its labels and `.paja` files, each under the part of
Paja it is for. Every problem comes with its fix. Outside a repository the repository checks fail, which is expected
until step 3.

## 3. Set up the project

**An existing repository**: in its checkout, run

```sh
paja init
```

It detects the stack, writes Paja's files on a branch, creates the work labels and opens one pull request. Read it
and merge it; Paja reads its files from the default branch only. Add `--ci` to also write a workflow that runs the
checks on pull requests when the repository has none.

**A new project**: `paja init --new` makes a local git project and commits a walking skeleton (a minimal app with a
passing test, a formatter, a linter, a CI workflow and Paja's files) as its first commit. Paja creates nothing on
GitHub: create an empty repository there yourself (no README, licence or `.gitignore`), then connect the project to it,
which pushes the first commit and creates the work labels:

```sh
paja init --new my-app --stack node
cd my-app
paja init --connect my-name/my-app
```

`rust`, `node` and `python` start from a ready-made skeleton; any other stack (`--stack go`) gets one an agent writes,
and nothing is committed unless its checks pass. Not sure which
stack? Leave `--stack` out on a terminal and Mestari plans the project with you first: it asks what you are building,
asks rounds of questions with a recommended answer each, then shows a plan, stacks included, and makes it on `y`:

```sh
paja init --new my-app
```

`paja project start my-app --about "a reading list web app"` starts the same interview one step at a time.

Either way the repository gets these files:

| File | What it does |
| --- | --- |
| `.paja/checks` | The commands Vasara runs on every change, such as the tests and the linter. A change lands only when they pass |
| `.paja/commands` | The programs agents may run besides local git, such as `npm` |
| `.paja/models` | The model for each agent role (builder, reviewers) |
| `.paja/high-risk` | Paths that make a change high risk, which then needs two reviewers who agree |
| `.paja/ci` | `none` when the repository has no CI, so Paja lands on its checks and reviewers alone |
| `CLAUDE.md` | What agents need to know to work in the repository, with a "Working with Paja" section |

Run `paja run --check` again in the checkout; every check should now be ok.

## 4. Write the first issue

Paja works on GitHub issues with the repository's work label: `factory`, unless `.paja/labels` names another. Write
one in any of three ways:

- In Claude Code, with the plugin installed (`claude plugin install paja --marketplace eppu-peltonen/paja`): talk
  through what you want, then `/paja:spec` writes the issue and shows it to you before filing it.
- From a terminal: `paja work draft "<what you want>"`, then `paja work file`.
- On GitHub: a new issue with the `factory` label.

A good issue names the goal, what done looks like, and what is out of scope, and is small enough for one pull
request. For example:

```markdown
Add a /health endpoint

## What to build
GET /health answers 200 with {"status": "ok"}, so the hosting platform can check the app is up.

## Acceptance criteria
- [ ] GET /health returns 200 and {"status": "ok"}
- [ ] A test covers it

## Out of scope
Checking the database or other dependencies.
```

It is good because a reviewer can check every line of it, and nothing in it needs a decision Paja would have to
guess.

## 5. Run it

In the checkout:

```sh
paja run --once
```

Paja syncs the issues, says which item it picked and where it will work, and asks `Go ahead? [y/N]`. Then, for at
most five rounds (more when the default branch moves on and conflicts), it prints what each step is doing:

- `round 1 of 5: Claude is building the change`: a builder agent implements the issue in its own worktree and
  commits.
- `running Vasara's checks`: the commands in `.paja/checks`, run against the commit.
- `reviewer 1 of 1 is reading the change`: an independent reviewer agent reads the diff against the issue.
- `opened <url>; waiting for CI`: the pull request is open on GitHub, and Paja waits for its checks.
- `landed #<number> (<url>)`: Paja merged it.

A failed check or any reviewer finding goes back to the builder for another round. The last line is the outcome:
landed, or escalated with a question.

## 6. When Paja asks

When a run can't decide something (reviewers disagree, five rounds weren't enough, or the issue needs a decision),
Paja escalates: it asks on the issue, labels it so it stands out, and Posti tells you: a desktop notification when
`paja` runs in a terminal (`paja settings set notifications desktop` gets one without), or a push URL such as an
ntfy topic for your phone (`paja settings set push-url <url>`); see [Notifications](./setup.md#notifications). Answer
in either of two ways, and the item goes back in the queue with your answer:

- In Claude Code, with `/paja:answer`.
- In a terminal: `paja work answer <number> "<your answer>"`.

Not sure what to answer? Talk it through with Mestari first, with
`paja work discuss <number> "<question, or what Paja should do>"`. Mestari replies, and when you say what to do it
writes the answer for you to confirm.

## 7. Keep going

```sh
paja run --every 5
```

This takes the next item after each one, and checks for new issues every five minutes while the queue is empty.
Ctrl-C once stops after the current step; twice stops at once. `paja settings` shows the usage limits (by default Paja
starts no new build once 90% of the session window or 95% of a weekly window is used), how often a kept-running Paja
checks for work, and its notifications.

`paja work list` shows each item's status and what its runs spent, and `/paja:status` in Claude Code summarises the
queue, with today's usage. `paja usage` (`--item <number>`, `--since <YYYY-MM-DD>`, `--json`; MCP tool `usage`) reads
the recorded steps back: per item the rounds, steps by role and model, tokens, turns, wall time and outcome, totals
per day and overall, and the median and 90th percentile per landed item. Steps whose usage couldn't be read are
counted as unknown, never as zero. Before leaving Paja running on its own, read [`safety.md`](./safety.md) again, and
see [`troubleshooting.md`](./troubleshooting.md) when something goes wrong.

## Leima without the factory

Leima holds a repository to its standard in Claude Code sessions you start yourself, with no `paja` command. Put
`leima` from a release (it is in the same archive as `paja`) on your `PATH`, then in a checkout of the default branch:

```sh
leima init
```

It makes the branch `leima/init` and writes only what is missing, so a second run changes nothing:

- the standard in `.leima/` (or nothing when `.paja/` already holds one): the checks and quick checks for the stack it
  recognises (Rust, Node, Python, Go, .NET), a structure budget, the protected names, the programs a session may run,
  and high-risk and boundary lists that start with the standard itself, `.claude/` and `.github/`. For a stack it
  doesn't recognise it leaves the commands for you to fill in, and says so;
- `.claude/settings.json`: `leima hook || exit 2` before each tool call and `leima hook --stop` when a session stops,
  added to what the file holds;
- `.github/workflows/leima.yml`: one job, with no condition, that installs this release's `leima` and runs `leima check`
  on every pull request;
- a section in `CLAUDE.md` (or `AGENTS.md`): changes land with `leima land`, and what `leima status` shows.

Each file's first line says what reads it. `leima init` commits and pushes nothing: review the files, commit them on
`leima/init`, open a pull request and merge it. From then on a session works on its own branch, `leima check` judges
its commit, a session that wrote nothing reviews it with `leima review`, and `leima land` merges the pull request once
`leima status` shows it has what it needs.

`leima doctor` checks that the set-up holds on the default branch, and exits 2 when a part doesn't: the standard
parses, the hook is registered and passes its self-test in open mode, the settings and workflows are high risk, the CI
job runs `leima check` on pull requests with no condition, and whether GitHub protects the default branch (when it
doesn't, or can't be read, the hook is the gate: a note, not a failure). `--json` prints each part's finding and fix.

To go from an idea to a landed change the same way each time, install Leima's skills (Taito) with
`claude plugin install leima --marketplace eppu-peltonen/paja` and start with its `setup` skill, which runs
`leima init` and explains what `leima doctor` finds. [`workflow.md`](./workflow.md) shows the steps (`setup`, `plan`, `build`,
`review`, `land`), which of them need a new session and why, and what you approve yourself.
