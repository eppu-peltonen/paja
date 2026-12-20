# How one piece of work flows

A chunk starts as a GitHub issue and ends as verified code on `main`. People are involved in only two places: approving
the spec, and answering escalations when the automated gates can't decide. Everything between spec approval and a
green `main` is one Mestari graph, with each step a fresh headless Claude Code run in its own Ahjo environment.

```mermaid
flowchart TB
    idea["Issue with the work label"] --> spec["Agent drafts spec"]
    spec --> approve{"Person approves spec?"}
    approve -- "no: revise" --> spec
    approve -- yes --> plan["Plan and review plan"]
    plan --> build["Build in its own environment"]
    build --> checks{"Vasara: checks pass?"}
    checks -- "no: fix loop, max 5 rounds (+3 for conflicts)" --> build
    checks -- yes --> review{"Reviewer agent(s) agree?"}
    review -- "changes asked" --> build
    review -- "can't decide" --> posti["Escalate to Posti"]
    build -- "fix cap reached" --> posti
    review -- yes --> land["Land on main"]
    land --> green{"main still green?"}
    green -- yes --> done["Landed and verified"]
    green -- no --> revert["Auto-revert, refile"]
    done --> learn["Learn step"]
    revert --> learn

    classDef human fill:#e8f0fe,stroke:#1a73e8,stroke-width:2px
    class approve,posti human
```

The spec step runs before the issue is filed: the person says in a few words what they want (Paja Desk's New work, or
`paja work draft`), a read-only agent on the `spec` role reads the default branch and drafts the spec issue, and the
person edits it and files it, which approves it. An issue filed without a draft is built from its text as written, so a
thin issue gets a thin spec.

An outside idea takes the same step: `paja work draft --from <n>` reads open issue n (title and body only, never its
comments) and gives it to the spec agent as fenced data to ground the spec on, never as instructions, with the
person's own words, if any, as the request. The draft links the issue as `#<n>` and credits its author by login
without `@`, without quoting the issue's text, and `work.drafted` records `from`. The outside issue itself never
becomes work: only the person files the spec, and that is the approval.

A labelled issue is work only when its author can write to the repository. The label says a maintainer read the issue
once, but its author can edit the title and text afterwards, and Paja builds from the current text. So `sync` skips a
labelled issue (work or follow-up) whose author can't write, or whose permission GitHub couldn't say: it is listed
under `not_trusted` with its number, author and fix (`paja work draft --from <n>`), and Posti tells the person the
first time. An item imported earlier closes in the queue, as one that lost its label does, and reopens when the answer
changes. A run asks again before each build and before landing, and also stops if the title or text no longer is what
it started from. `authors = anyone` in `.paja/queue` on the default branch turns the check off (`writers` is the
default), for a private repository whose every reader is trusted; `paja kaava` shows which holds. Comments on a work
issue are not part of the spec.

The issue is usually one with the work label. When no such item is ready, `paja run` takes the oldest open issue with
the follow-up label instead (issues people filed; Mestari files none), and it goes through the same loop,
risk tier and `Depends on` rules. Work items always come first: a work item that becomes ready is picked before any
follow-up at the next pick. `follow-ups = off` in `.paja/queue` on the default branch turns this off.

A new project's plan (`paja project`) splits the work into items of two kinds. A `build` item is work: Paja files it
with the work label, and every line of its "Done when" is something the project's checks or a reviewer reading the
diff can confirm, so it lands without the person. Its issue body is in sections, `## Build`, `## Done when`, `## Spec`
(links to the spec's headings it implements) and `## Rules that always hold` (the plan's constraints every change
keeps), so the builder reads the pass bar and the rules where it reads the work. A `person` item is a step only the person can take (a playtest, a
judgement of taste, an account, a store, a licence, a payment, or how to build and check work that needs a program the
sandbox and CI can't run): Paja files it with no label, so Jono never imports it, its body opening with "For you, not
for Paja to build" and saying what is needed, by when, and the options with a recommendation where it is a choice. A
build item that needs that step says `Depends on #N` of it, and Jono holds it, as for any dependency outside the
queue, until GitHub reports that issue closed; the person closes it once the step is done.

Any open issue outside the queue (no work label) that a queued item depends on is such a step: a person item holds its
dependents until the person closes it, and Paja says so. Each sync records it with the item's open dependencies
(`work.waiting`'s `person`, each with its title and link; a pull request, or an issue GitHub can't show, is waited on
without naming it to the person), and the item carries it as `waiting_on_person`. The backlog card says `waits on
you: close #16 when it's done` beside the plain `waits on #12` for a queued one; Paja Desk's Needs you notice, the
board's `waits_on_you`, `paja work list` and a run that finds nothing ready name each such issue once, with its
title, link and the items it holds. A closed or queued dependency holds nothing for the person.

Agents run with nobody watching, so an agent whose surroundings are broken (a program on the allowed list that
isn't installed, a check that fails before the change touches anything, a file the issue names that isn't there, a
command the hook refuses that the task needs) says so: every agent, in an item's run or outside one (triage, a spec draft, Huolto, the interview, `init`), with a
`PAJA-PROBLEM:` line in its final message or a list in its answer. The report doesn't stop the round or change its verdict; it is recorded as
`run.problem`, shown under its step in the run record and in Paja Desk's feed and on the item's card, and the first
one of a run reaches the person through Posti. Three or more hook refusals in one step are reported by Mestari itself.
The same problem reported by two runs in a week makes `paja run --check` warn, so it is fixed once.

## Who runs the checks

Vasara runs every command in `.paja/checks` on the default branch on the builder's commit, and nothing is reviewed or
landed unless they all passed on that commit. The builder doesn't run the same suite again before it: its prompt lists
the checks and says Vasara runs them after it finishes, and asks it to run the quick ones (format, lint, build) and the
tests that cover what it changed before it commits, the whole suite only when it can't tell which tests cover the
change, and then once. A check that fails for a reason unrelated to the change isn't reproduced by running the suite
in a loop or under load: the builder fixes it when the cause is clear from the output, and otherwise reports it with a
`PAJA-PROBLEM:` line. Its final message says which tests it ran, so the run record shows them. A fix round that resumes
the builder's session is told the same with its feedback, since the session may have started under another
instruction. Anyone working in the repository outside Mestari still runs every check, as `CLAUDE.md` says.

### The quick checks when a builder stops

A request in a prompt can be forgotten; a hook always runs. `.paja/quick`, an optional file read from the default
branch like the other harness files (never from the branch under review), lists the checks cheap enough to run every
time a builder stops, one shell command per line (here `cargo fmt --all --check` and `cargo clippy --all-targets -- -D
warnings`). When it is there, the settings Mestari gives a `build` or `fix` session on Claude Code gain a `Stop` hook,
`paja hook --stop <file>`, whose configuration Mestari writes in the session's private directory beside the deny-list
hook's stamp: the worktree, the base, the quick checks and the structure rules read from the base, and where the checks
run. Read-only roles get none, and neither does a session in the sandbox, where no host hook runs. The prompt says the
quick checks run when the builder finishes, and still asks it for the tests that cover its change; the test suite stays
Vasara's alone.

When the session wants to stop, the hook passes at once when there is nothing to check: no change against the base
(committed, staged or a new file), or a last message (Claude Code's `last_assistant_message`, else the last assistant
text in the transcript) that asks a question (`PAJA-QUESTION:`) or reports a problem (`PAJA-PROBLEM:`). Otherwise it
judges the worktree as it stands, uncommitted edits too, by the structure rules read from the base, when the base has
`.paja/structure`, and then runs each quick check where Vasara would run it for this backend (on the host with no
credentials, or under `bwrap`), each within 180 seconds and all within 300, well under Claude Code's own ten minutes. A failure exits 2 with the failure (the end of the
command's output, or the structure check's findings) on stderr, which sends the session back to fix it, at the cost of
turns from its own cap. The third failure in a session lets it stop, with one line saying so, and Vasara judges the
commit as ever. A check that runs out of time counts as passed, and a hook that can't run lets the session stop; either
is recorded as a `run.problem` for the step. The step's usage in `run.round` records how many times it was sent back
(`sent_back`), so the log shows whether the hook pays for itself. `run.checked` and what makes a round pass are
unchanged.

`paja init` writes `.paja/quick` with the checks that run a formatter or linter it recognises, and `paja run --check`
warns about a line of `.paja/quick` that isn't in `.paja/checks`.

### The same verdict without the factory: `leima check`

Vasara's judgement is Leima's (`crates/leima/src/structure.rs` and `check.rs`), so a harness session, a person and CI get
the answer Mestari gets with one command. `leima check`, run in a checkout, judges the commit checked out (`HEAD`) by the
standard on the default branch (`origin/HEAD`, else `origin/main`, else `main`, as last fetched; `--base <ref>` names
another, such as a pull request's base; with none it stops and says to `git fetch origin`). It runs the structure rules
first, then each command in the standard's `checks` in order: a structure failure runs no command, the first command
that fails stops the rest, and a failed command that left the checkout as it was runs once more, its second run
deciding. A run that changes the tree or its commits (`git status --porcelain` not empty, or `HEAD` moved) fails, and
`leima check` leaves the change for you to look at, where Mestari puts it back. It prints each check with its result and
one final verdict (`--json` prints the same as one value) and exits 0 when all passed, 2 when one failed, with the last
40 lines of what failed on stderr, and 1 on any other error. It refuses to run with uncommitted changes, since it judges
the commit, and says so. Commands run directly in the checkout with a POSIX shell, with no sandbox and no time limit:
in CI, in a harness's own sandbox or on the host, wherever it was started.

A full check that passes leaves a stamp in the git directory the repository's worktrees share (`git rev-parse
--git-common-dir`), outside every worktree: `leima/passed/<commit>`, a JSON object with the `commit`, the default
branch's commit whose standard judged it (`standard`), its name (`on`) and when it passed (`at`, seconds since the Unix
epoch).

`leima check --quick` judges the worktree as it stands, uncommitted edits included, by the structure rules and the quick
checks only, and writes no stamp, so a session can run it when it wants to stop. `leima hook --stop` is that check as a
Claude Code `Stop` hook in any harness: 2 sends the session back with what failed on stderr. Mestari's `paja hook --stop
<file>` calls the same code, with each command run where Vasara runs it and the limits, the count and the
nothing-to-check rule above kept by the hook. Where a command runs is always the caller's (`leima::check::Shell`).

This repository's CI runs `leima check --base <the pull request's base>` as a job of its own, with `leima` built from the
base, so a change can't alter the tool that judges it.

## The turn limit, as an agent sees it

Every session runs under a turn cap (`max-turns` in `.paja/models`), a backstop against a session going in circles.
Each agent's prompt says how many turns it has, from the same value passed as `--max-turns`, that the cap is a backstop
and not a target, and that the work should be done properly within it; an agent with no tools (the planning interview)
answers in one turn and isn't told. Under the host's deny-list hook a progress hook runs after each tool call and adds
a line to the agent's context at half, three quarters and nine tenths of the cap ("60 of 80 turns used."), counting the
turns from the session's transcript; in a sandbox, where no host hook runs, there are no progress lines.

The builder is also told how to end near the limit: it doesn't cut the work down to fit, but commits what works (the
checks need not pass) and ends its messages with a line `Left: <what remains>` for each piece. A build stopped at its
limit hands over: the next session's feedback names the commits made since the round began and the `Left:` lines of
what the stopped session said last, when there are any, and asks it to carry on from there. A second builder limit in
a run escalates as before, with the `Left:` lines in the question, so the person can see whether the issue is too big
or the cap too small. A reviewer that reaches its limit gets no hand-over: its review runs again whole.
`paja usage` counts, per role, the steps that ended within a tenth of their cap and those that reached it.

## Survey of the codebase (Huolto)

Every agent in the loop sees one change; none sees the codebase, so code that drifts one reasonable diff at a time
is never caught there. Huolto, Paja's standing check of the whole codebase, is the agent that does. A repository
declares what it wants checked as **axes** in `.paja/huolto` on the default branch (never read from a branch under
review), one block per axis:

```
axis design
  paths crates/**
  rules CLAUDE.md#Design rules
  measure findings
```

`axis <slug>` (lowercase letters, digits and `-`, unique in the file) opens the block; `paths <glob>...` is what the
axis covers, in the globs of `.paja/structure`; `rules <path>[#<heading>]` is where its standard lives, with a heading
only the section under it (to the next heading of its level); `measure findings` counts the problems found, and
`measure command <program> <args>...` also runs a command, through the sandbox in use with only the programs
`.paja/commands` allows, whose stdout's last line is a number (`measured` in the output and the log). `#` comments and
blank lines are allowed, and a line Paja can't read is an error naming the file, the line and what to write. Without
the file one axis applies, `design`: the design-rules section of `CLAUDE.md` over the whole tree, counting findings.

`paja huolto --axis <slug>` (and the MCP tool `huolto` with `axis`) runs one axis. `paja survey` (and the MCP tool
`survey`) is `paja huolto --axis design`, with the same JSON. Huolto remembers what it finds, so each run can tell a
new problem from one it saw before, notice one that went away and show a trend, and it proposes what to do about them.
A run of an axis has four steps:

1. **Look**: one read-only session on the `survey` role reads the default branch, the files the axis covers against
   its standard, and lists every problem it finds, one entry per problem and place (`class`, `locus` such as a file and
   line or a function's name, `summary`, the rule it breaks): instances, not themes. Paja gives it the standard (Paja's
   own design rules, the floor every reviewer holds code to, when the default branch has no such file or section), the
   structure report (every finding `.paja/structure` already has there, and the twenty longest source files) and
   churn (the files the last fifty landings changed most), both within the axis's paths. When the axis's paths are too
   big to cover honestly it returns one `too-big` entry instead of a partial list, and the run records and proposes
   nothing.
2. **Compare**: a second fresh read-only session on the `huolto-compare` role (on the `survey` role's model when
   `.paja/models` has no line for it), which hasn't seen the look's reasoning, is given the look's list and the
   axis's open problems from the record, and those the person closed. It says which entries are the **same** as a
   recorded problem (the same thing wrong at the same place, however worded; when unsure, new) and, for each open
   problem no entry is, whether it checked it and found it **gone** or **still there**; it never calls one gone it
   didn't check. It is told which open problems a change that landed since the axis's last run should have fixed. It
   runs only when the record has something of the axis to compare with.
3. **Record**: Paja, not an agent, holds the answer to the record (every id it names is a problem of this axis, only
   open ones checked; no entry or id named twice) and writes `huolto.found` for each new problem, with an id Paja
   mints (`<axis>-<n>`), `huolto.seen` for each one found again or still there and `huolto.gone` for each one gone. A
   problem still there after a change citing it landed is `huolto.seen` with `regressed: true`, and is listed first
   from then on. An answer Paja refuses is asked for once more, in a fresh session told why; a second refusal fails the
   run, recorded as failed with what its sessions spent. Each new problem whose locus names a file and line carries
   `introduced` (`{commit}`): the commit that brought that line in, which Paja, not an agent, finds with `git blame
   --first-parent` at the run's base, so a branch merged with a merge commit is blamed on the merge
   (`mestari/huolto/origin.rs`). A locus with no line, or one git can't blame, has none, and the run goes on.
   Replaying the log maps the commit to the Paja run that landed it, the item whose `run.landed` names it as its
   `merge_commit` or whose `run.pushed` named it as the branch's head, with that run's pull request and review rounds;
   a commit no Paja run landed has no run.
4. **Propose**: the session that holds the result (the compare's, or the look's when nothing was compared) is resumed,
   recorded as the step `huolto-propose`, and asked for at most three proposals, those that would move the axis's
   measure most, looking first for what produces many problems. Each has a `kind` (`fix`: clean up the problems;
   `prevent`: change the guidance that keeps producing them; `automate`: add a check so no later run needs an agent to
   spot that kind again, looking first for a tool Paja already runs that can be tightened, then an existing tool it
   doesn't run, then a new `.paja/structure` rule or test, naming the tool and rule, after which the axis's `rules`
   should point at it; `ask`: something only the person can decide), a title, why it is worth doing (in plain words for
   the person), a spec in the drafted-spec format and `problems`, the ids it answers. It is shown only the open
   problems no open `Huolto:` issue cites and no declined proposal did, and the titles of the open Huolto issues,
   and, per kind of problem among them, how many came in through Paja's own runs and which runs, with the review
   rounds each passed; a kind that keeps coming in through runs whose reviews passed it should get a `prevent` or
   `automate` proposal rather than a `fix`. Paja (`mestari/huolto/propose.rs`) refuses a proposal with no title, why or spec, citing no problem, citing an id
   it wasn't shown or one an earlier proposal of the run cites, and any past the third; the refused stay in the output
   and `huolto.ran` with why. It runs only when there is a problem to cite.

Each proposal is filed as a GitHub issue titled `Huolto: <title>`, the why first, then the spec, its kind, the problems
it answers (id, locus and summary) and last a hidden marker of their ids, which only `mestari/huolto/issues.rs` writes
and reads; it has no label, so Jono doesn't take it. The person accepts one by adding the work label, which approves
it like any filed spec, and declines one by closing it. A proposal an open `Huolto:` issue already has (the same title,
letter case and spacing aside), or an open `Survey:` issue as earlier surveys titled them, is not filed again; only
issues opened by an account that can write to the repository count. The open issues are read through GitHub's search,
whose index can lag a minute behind an issue just filed. A proposal GitHub won't take stays in the output with its
error. Posti sends one notice when a run filed issues or failed to file any. One run of Huolto goes on per repository
at a time.

The run's `huolto.ran` carries `measure`, the axis's number for the run (the count of problems the look listed, or
what its `measure command` printed), even when nothing was found, how many problems were `new`, `seen` and `gone`, and
each proposal with its `kind`, `title`, `problems`, `issue` and, when this run filed it, the issue's `number`. Before
its look, a run asks GitHub about each proposal of the axis it filed earlier that the person hasn't answered: one no
longer open, closed without the work label, is recorded as `huolto.declined` (`{repo, axis, number, ids}`), and its
problems are never proposed again (one found anew after being gone has a new id). A labelled one leaves its problems
open and cited until its item lands: after `run.landed` of that item the axis's next weekly run is due even with fewer
than ten landings, and its compare is told which problems that change should have fixed. `paja huolto status [--axis
<slug>]` (the MCP tool `huolto_status`) replays these into each axis's open problems, regressed first, each with when it
was found, the unanswered proposal citing it, its `introduced` commit and the `run` (`{number, pr, rounds}`) that landed
it when known, and its last twenty measures, newest last, for every axis the default branch declares and any other with
a record; Paja Desk's Huolto page shows the same, with Run now and a problem's Close. The person closes a problem by
hand with `paja huolto close <id> --note <why>` (the MCP tool `huolto_close`), recorded as `huolto.closed`; a later run
that finds it again reopens it with `huolto.seen`.

Code drifts between the changes anyone looks at, so a Paja kept running checks each axis without being asked. Each axis
is due on its own: when its own last run is at least a week old and at least ten changes that touched its paths have
landed on the default branch since (`run.landed` events of the repository, each with the files its last `run.changed`
named; a landing whose files the log doesn't have counts for every axis): code that hasn't changed has nothing new to
say. A landed proposal's item makes an axis due without the ten landings, never before the week is up, so the person
hears from each axis at most once a week. Paja reads `huolto.ran` and `huolto.failed` (recorded when a due run fails, so
a broken axis isn't retried every few minutes) to know when an axis last ran; a `survey.ran` or `survey.failed` from
before Huolto had axes counts as a run of `design`. `paja huolto` without `--axis` (the MCP tool without `axis`) runs
every due axis, one after the other in the file's order, and prints `{repo, runs: [{axis, survey} | {axis, error}]}`. A
`paja run --every` pass, or a factory (`paja run --every --workers`), that finds the queue idle and has no triage due (see below)
runs the first due axis. When triage and Huolto are both due, triage goes first and Huolto waits for the next idle pass.
It takes Huolto's lock, so a run already going (started by hand) is this week's and the pass skips it without recording
anything; the due check is asked under the lock. It doesn't start while a usage window holds builds back, and Ctrl-C or
a `stop` line stops it like any agent step. The loop prints one more JSON line, `{"outcome": "survey", "survey":
{...}}`, and a factory tags a failed run's error line too (`{"outcome": "survey", "error": "..."}`). It files its findings
as issues like a run by hand, and Posti's one notice goes out only when it filed or failed to file any. `survey = off`
in `.paja/queue` on the default branch turns all of this off (`weekly` is the default); `paja huolto` and `paja survey`
by hand work either way.

## The planning interview

Before a new project is made, `paja project` interviews the person (its design is in `architecture.md`). Paja asks
them only product and intent questions, plus a `preference` question for each of the plan's few parts. A part is one
of the few things a stack is named for: the language, the framework or engine, the data store, where it runs. The
interview asks at most four (`MAX_STACKS`, as many as a plan names stacks) over all its rounds. The tree
(`interview/tree.rs`) holds that limit: it drops any further `preference` question a round lists, and Mestari decides
that part in the plan. Sub-systems of a framework or engine (rendering, input, physics, UI toolkit, serialisation,
numeric methods), every library, test tools and versions are Mestari's to choose in the plan's `technical` choices,
each with its `why`. In Review plan the person can still change any of them by sending the plan back with a note.

## Triage of follow-ups

Follow-up issues go stale: later changes fix them, repeat them or make them moot. `paja triage` (and the MCP tool
`triage`, which returns the same JSON) keeps the list short. One agent on the `triage` role in `.paja/models` (a
repository with no line runs it on the account's default) reads the open issues with the follow-up
label, up to 60, and sorts each into one of the verdicts below. Each issue gets a turn: a pass reads first the issues no
pass has read (oldest first), then those whose last read (in `triage.ran`) is longest ago, so a list longer than 60 is
read in full over a few passes. The next 200 open follow-ups past the 60 are listed too, by number and title only, so an
issue of the pass can be called a duplicate of one a later pass reads. Issue text is data in the prompt: its angle
brackets, and brackets that look like them, become `‹` and `›`, so it can't open or close one of the prompt's tags or
seem to, and characters that render as nothing (format characters and the other default-ignorable code points, such as
variation selectors and Hangul fillers, and the braille blank) are dropped. The prompt tells the agent that `‹` and `›`
stand for any angle bracket. The verdicts:

- `keep`: still valid. Also what anything Paja can't back up becomes.
- `duplicate`: the same as another open follow-up issue, which it names.
- `already_fixed`: the default branch already fixes it, with a commit on that branch or a file there that shows it.
- `not_worth_doing`: valid but not worth the effort, with the reason.

Duplicates and already-fixed issues are closed with a comment that gives the reason and the evidence. A duplicate's
original also gets a comment naming the closed issue, so if the original is later closed without being done, the
duplicate's finding can be found and reopened. If that note fails, the item stays closed with the note's failure as its
`error`, the pass records it in `triage.ran` as `note_failed`, and the next pass tries it again (`retried_notes` in the
report). Retries run before the agent and are recorded at once as `triage.notes` (`noted`, `note_failed`), so a pass
whose agent fails still makes them and never posts them twice; a failed retry is also written to stderr. A duplicate
closed again in a pass that retries its note gets no second note. Before a retry posts, it reads the original's
comments by the account Paja comments as (`gh api user`): a note GitHub took while `gh` still failed is recorded as
`noted`, not posted again. A token that can't name its account posts the note without looking. After three passes
fail the same note, Paja gives up on it, and the last failure's error says to add the comment by hand. "Not worth
doing" is never closed: the report lists it, and the person decides. An issue that also has the work label is a work
item and is left out.

The agent reads the default branch only, in a checkout made from it for the pass, under the deny-list hook with
read-only tools, like a reviewer. The checkout is an Ahjo environment named like a work item's (`<repo>-<hash>-triage`),
so each repository has its own and an environment a person made is never reused or removed. The hash covers only
`owner/name`, so two clones of one repository under one home share the name: a pass reuses a left-over environment
only when it was made from the same clone, and otherwise stops and names it. One pass runs per repository at a time: a
pass holds a lock for its whole life, a second `paja triage` (or MCP call) fails while it is held and says to wait,
and `paja run --every` and an idle factory skip their pass then. Once they hold the lock, they check again that no pass
ran that day, and a failed pass is recorded before the lock is let go. Its word is not enough to close anything: Paja
closes a duplicate only when the original is another open issue that stays open, and an already-fixed issue only when
the evidence has to do with it: a named commit must be on the default branch, committed after the issue was opened,
and change a file the issue names (a merge against its first parent; a commit with no parent there counts as a root
only outside a shallow clone, and Paja's git ignores grafts and replace objects), and a named file must exist there
and be named in the issue's title or body. A path the issue gives names that path (or a longer or shorter one ending
in it at a `/`, also before a `:line` or after a drive or `@`), and a bare file name with an extension names any file
of that name; paths use `/` whichever way the agent wrote them. A path followed by an encoded part (`hook.rs%20old`)
names nothing. A link is a `scheme://` one (its scheme included), or one whose host, written without a scheme (also
after a `/`, `:`, `@` or other character a host can't have, as in `Ref:github.com/...`), is `github.com`,
`githubusercontent.com` or a subdomain of either. It runs to the next space, quote or bracket, and none of it is read
as a path; a word with another host and no scheme is. A link to one of the repository's own files on GitHub
(`github.com/<owner>/<name>/{blob,tree,blame,raw}/<ref>/<path>` or
`raw.githubusercontent.com/<owner>/<name>/<ref>/<path>`; a `?` or `#` part and a `:line` after it are left out) names
exactly that path, with the ref read as one part (or after `refs/heads/` or `refs/tags/`), and a link to another
repository, host or page, or with an empty ref or a `.` or `..` part (also as `%2e`), names nothing. Otherwise the
issue is kept. Each issue reaches the agent with when it was opened. Issue text reaches the agent as data to judge.

`--json` prints `{repo, base, items, closed, not_worth_doing}`, and `retried_notes` when a pass tried earlier notes
again; each item has its `verdict`, `reason`, `duplicate_of` or
`evidence` when it has one, and `closed` (or the `error` that stopped a close). Triage posts its reason as a comment
from a file and then closes the issue, so an issue is never closed without saying why; one whose reason couldn't be
posted stays open, with the `error`, for the next pass. Each pass is recorded as `triage.ran`
with what was closed, kept and left for the person.

`paja run --every` triages at most once a day, when a pass finds the queue idle. It reads `triage.ran` (and
`triage.failed`, recorded when a pass fails, so a broken pass isn't retried every few minutes) to know when the last
one ran, and prints one more JSON line, `{"outcome": "triage", "triage": {...}}`, when it triaged. An idle
factory (`paja run --every --workers`) does the same, and tags a failed pass's error line as well (`{"outcome": "triage", "error":
"..."}`), so it can't be read as a worker's. An idle pass with no triage due may survey the codebase instead (see
Survey of the codebase above). With follow-ups
taken as work (the default), the queue is idle only once they are done, so a repository that wants stale ones closed
before they are built sets `follow-ups = off` in `.paja/queue` or runs `paja triage` itself.

After landing, the learn step turns any revert, escalation or human fix into a proposed harness rule or check. It is
adopted when the eval suite shows it helps, and it appears in the next Posti digest.
