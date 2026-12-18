# Usage: how much of a Claude plan Paja uses

Every agent step Mestari starts runs on your Claude plan and counts against its usage limits. This page says what one
work item usually takes, what drives the cost, and how to watch it.

## What one item usually takes

Measured on 2026-11-27 with `paja usage` on Paja's own event log (a Rust project), over 44 landed items:

| Per landed item | Median | 90th percentile |
| --- | --- | --- |
| Review rounds | 1 | 2 |
| Tokens (input, output, cache read and cache write) | 781,385 | 3,523,605 |
| Wall time | 4 min 34 s | not measured yet |

These are Paja's own numbers. Other projects, with other sizes and slower checks, will differ; run `paja usage` after a
few items to get yours. Most of the tokens are cache reads, which a session pays each turn it re-reads its context.

## What drives the cost

- **Roles.** A normal item is a build step, a first review and, for high-risk changes, a second review. A review that
  asks for changes adds a fix step and a re-review. Items that take more rounds cost more.
- **`.paja/models`.** One line per role sets its model and optionally its effort. Models differ most in cost: the
  build and fix roles are the most steps, the first review reads the most. A role with no line runs on your account's
  default model.
- **Models in Settings.** Paja Desk's Settings, under **Models for** a repository (or `paja settings model <role>
  <model>`), pick a role's model for that repository from a dropdown, over its `.paja/models` line, without a pull
  request: for example Fable for build and review while a new project's design is young, then `.paja/models` again to
  follow the file.
- **`max-turns`.** Caps the turns of one session of a role (80 for build and fix, 30 for reviews when no line says
  otherwise). Fewer turns cap the worst case, at the price of an item sometimes needing another round. Every agent is
  told its cap in its prompt, as a backstop rather than a target, and, under the host's hook, how many turns it has
  used at half, three quarters and nine tenths of it. A builder that sees it won't finish commits what works and names
  what is left in `Left:` lines; a build stopped at its cap hands its commits and those lines to the next session.
  `paja usage` shows how close sessions come: per role, the steps that ended within a tenth of their cap (`near`)
  and those that reached it (`hit`), in `turn_limits` with `--json` and as one `turn limits:` line when either is
  above zero. Raise a cap that sessions keep reaching; lower one they never come near.
- **Workers.** `paja run --workers N` runs N items at once, so a window is used up N times as fast.

The `.paja/models` that `paja init` writes, and Paja's own, are the default to compare with. Every role that shapes a
change or stands in for the person runs on opus: build (which decides how a change is made) and fix (which carries the
change on through later rounds), the first review, the second high-risk review, the arbiter, which stands in for the
person, plan (whose guess of the files an item touches keeps workers apart), spec (which drafts the issue the builder
and reviewers work from), survey (which judges the whole codebase) and interview (`paja project`, a new project's
questions and plan). Interview runs before there is a repository, so no `.paja/models` reaches it: it runs on opus
unless you choose another model for it in Settings, where your latest choice in any repository holds. The normal-risk re-review, which checks a fix
against the earlier findings, runs on sonnet, and so does triage, which only sorts follow-ups. Init, which runs once per
repository and whose findings Paja checks against the default branch's files, runs on haiku in Paja's own file and on
the account's default model where `paja init` wrote the file. Builds and claims hold at 90% of the session window and
95% of a weekly one. For a smaller plan, copy [`usage-models.example`](./usage-models.example) to `.paja/models` on your
default branch. It moves build to sonnet, fix, the re-reviews, triage and plan to haiku, review and spec on sonnet,
lowers the turn caps and starts no build once 80% of the session window or 90% of a weekly window is used. Expect
cheaper items that sometimes need more rounds; if it does, raise the caps.

## At a usage limit

When a step stops because the plan's usage limit is reached, the run stops, keeps the work and resumes after the reset.
When a recorded usage window is nearly used up, Mestari starts no build or claim until that window resets; the review of
a change already built still runs in that round, and later passes start nothing until the reset. Each of the plan's
windows is judged on its own share: the session (five-hour) window from 90% used, a weekly (seven-day) window from 95%.
Change them under **Usage limits** in Paja Desk's **Settings**, or with `paja settings set session-limit <percent>` and
`paja settings set weekly-limit <percent>`; they apply to every repository on the machine. Set, they win over a
repository's `window <percent>` and `window weekly <percent>` lines in `.paja/models`, which otherwise decide. Claude
Code's warning alone holds nothing back, since it comes well before a weekly window is full; a `rejected` status (the
limit itself) holds until its reset. A changed `window` line applies from the next hold; one already recorded lasts
until its window resets. Changing a limit in **Settings** releases a hold Paja made, and the next build is judged by the
new limit; Claude Code's own limit still holds until its reset. `paja run --check` warns when none of the latest five
steps reported a window.

A factory (`paja run --every --workers`, or Start in Paja Desk) pauses the same way: it starts nothing until the window
resets, Paja Desk's header shows **Paused** with a line under the bar saying until when and which window holds it, and
`paja factory status` says so too. Raising the limit in **Settings** starts it again within a few seconds; a changed
`window` line in `.paja/models` waits for the reset.

A window can be reset early, and Paja only learns how much is used when a Claude Code session reports it. So a paused
factory checks every 30 minutes with one tiny session (no tools, the cheapest model, a fraction of a cent) and goes on as
soon as the window is under its limit. **Check usage now** on Desk's pause line, or `paja factory check-usage`, checks at
once. The check runs where the agents run (in the sandbox, when Paja uses one), so it reads the account they use.

## Watching spend

```sh
paja usage                    # per item and per day, with the totals and the figures above
paja usage --since 2026-11-01 # only steps from that date (UTC)
paja usage --item 177         # one item
paja --json usage             # the same as JSON
```

Per item you get the rounds, the steps by role and model, tokens, turns, wall time and outcome. Steps whose usage
couldn't be read are counted as unknown, never as zero.

For the whole story of one item, with what each step spent, read its run record:

```sh
paja work record 177          # Markdown: spec, plan, rounds, reviews, escalations, landing, spend
paja --json work record 177   # the same parts as JSON, with the Markdown as `markdown`
```

The record comes from the event log alone. Per round it lists each step's role and model, Vasara's checks, the files
changed, each reviewer's verdict, the findings and whether the next round settled them, and each step's cost, tokens and
time. It ends with the totals per role and model. As in `paja usage`, a step with a token figure missing counts as
not recorded and adds nothing; a step with tokens but no cost adds its tokens and time.

`paja usage` counts finished rounds. While a round runs, `paja factory status` and Paja Desk's workers and `Spend:` also
count what its agents spent so far, updated every 30 seconds: the tokens as they come, and each agent's cost once it
finishes, so the cost shows a `+` until then.
