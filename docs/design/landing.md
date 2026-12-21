# How changes land

No human reviews pull requests, except at the safety boundary (below). People set intent, approve specs and answer
escalations; agents review and land code.

## Gates

| Tier | What puts a change here | Gate before landing |
| --- | --- | --- |
| Standard | Everything not listed below | Green CI, Vasara's checks, and one independent reviewer agent that did not write the change |
| High risk | Sandbox and secrets handling, the deny-list hook, landing and revert logic, Vasara's rules, the harness evals, the event log's format; in target projects also auth, money, data migrations, public APIs and security | Green CI, Vasara's checks, two independent reviewer agents who must agree, and the full eval suite; and, since the factory's reviewers are all Claude Code sessions, one maker's, the owner's approval (`leima land`'s rule) |

Automation sets the tier from the files and areas a change touches. A tier earns more autonomy only while its revert
rate stays low. Every landed change is re-verified on `main` and reverted automatically if it turns `main` red.

### The safety boundary

A builder and two reviewers are the same kind of agent reading the same issue, and a change that loosens what an
agent may do loosens it for every later run. So the few files that set an agent's limits wait for one person's
decision between review and the merge, and nothing else does. The standard's boundary list (`.leima/boundary`, or
`.paja/boundary` when there is no `.leima/`) on the default branch lists them as path prefixes, in the format of the
high-risk list; it is never read from the branch under review, so a change that empties it still waits. A missing or
empty file names no path. Every entry must be high risk too: `paja run --check` reports one the high-risk list doesn't
cover as failed, and in Paja's own repository a test fails on an entry that names no file. Paja's list is the
deny-list hook (`hook.rs` and `hook/`), the sandbox, how agents start (`mestari/agent.rs` and `agent/`),
`.leima/checks`, `.leima/commands`, `.leima/high-risk`, `.leima/boundary` and `.github/`; files that change often
(`.leima/structure`, the round loop, landing, the event log) stay behind the two reviewers alone.

- **When.** Whether a change needs the person is Leima's gate's answer (`leima::land::decide`, asked in `decide.rs`
  through `RunState::landing`): an approved change that lacks the owner's approval goes on as `Then::Hold` instead of
  `Then::Land`. That is a change touching a boundary path, and also every high-risk change the factory builds, since
  its two reviewers are Claude Code sessions, one maker's, and the gate takes the owner's approval as the second view.
  It is pushed, its pull request opened, labelled `needs-owner` as `leima land` labels it, and CI waited for as for any
  landing (a red CI goes back to the builder, and a late one is waited for again with the change still held), and then,
  instead of the merge, the run escalates with reason `boundary`, or `high_risk` for a change that touches no boundary
  path: `run.escalated` records `boundary` with the paths (none for a high-risk change), the pull request, the base the
  checks passed on and the approval (the commit, the reviewers, the findings), and `paja run` reports the reason.
- **Only the person answers.** The arbiter is never asked; Posti tells the person as for any escalation, and `paja
  work discuss` stays read-only. The question names the files, the commit and the pull request, which the person reads
  on GitHub.
- **Approve.** An answer whose first word is `approve` approves, and is kept as the owner's approval of that commit in
  `leima/approvals/` (of its boundary change too, when it touches one), where `leima status` and `leima land` count it.
  The next run lands that commit without building or reviewing it again, in the round it was held in, on the
  condition an earlier approval always holds by: the item's
  branch is still at that very commit, untouched. Paja's own merge of a moved default branch is checked again, as at
  any turn to land, and the approval moves to that merge once it passes. If the branch moved otherwise, the approval is
  void and the round loop starts over, which ends at the person again. The approval is used once: any round, escalation
  or landing of the item after it takes it back.
- **Reject.** Any other answer is a rejection: the item is queued again and the builder gets the person's words, as
  with any answer.

### When a review counts in Leima

Mestari trusts a review because it started the reviewer itself, read-only. A review a harness runs (a session the
person started, under `leima hook`) is trusted by another proof, the hook's notes of which session wrote what
(`docs/safety.md`), and the rule is Leima's (`crates/leima/src/review.rs`):

- **The verdict.** `leima review --approve` or `leima review --changes "<what must change>"` (`--commit`, default
  `HEAD`) is run from inside the reviewing session. The hook can hand it nothing, so when it allows a call whose whole
  command is one `leima review`, from the main session (no `agent_id`) and not chained with another command, it leaves
  a ticket in `leima/tickets/` in the git directory (the session, the harness, the worktree the call ran in, the
  command's words, the time) and notes `review` under the session (`crates/leima/src/ticket.rs`). `leima review` takes
  the one unused ticket from its own worktree (resolved as the hook resolves it) that matches its own words and is
  under a minute old; with none or more than one it refuses and says to run it again. A `leima review` that earned no
  ticket, such as a subagent's call in the same worktree within the minute, can still take that worktree's ticket. The verdict is
  kept in `leima/verdicts/<commit>/` with the commit, the session, the harness and its maker (Anthropic for Claude
  Code, OpenAI for Codex), and is never rewritten. Mestari keeps its reviewers' verdicts there the same way
  (`mestari/verdict.rs`), recorded by Mestari rather than through a ticket.
- **When it counts.** A verdict counts for a commit when it is for that very commit (a new commit ends it; after a
  fix the same session may review again), and its session has no write and no commit in the hook's notes for the
  repository, and is the session of no commit on the branch since it left the default branch (a commit note holds the
  commit it was made on). A session with no notes at all doesn't count, since nothing shows it ran under the hook; a
  reviewer Mestari started is the exception, as its hook refused every write. A verdict that doesn't count is kept,
  and `leima status` gives the reason. Each session's latest counting verdict is what the commit has; one that asks for
  changes holds the change back.
- **What a change needs** is one function of its changed paths and the standard on the default branch: one counting
  approval at standard risk; on a high-risk path, two from two makers, or one and the owner's; on a boundary path,
  that and the owner's boundary approval.
- **The owner.** `leima approve` records the owner's approval of one commit and `leima approve --boundary` their
  approval of a boundary change, in `leima/approvals/<commit>/`. The hook refuses both in every session, and the
  command refuses itself when its input is not a terminal or `CLAUDECODE=1` says Claude Code started it.
- **`leima status`** says what the head of the branch checked out has and still needs, with `--json`.

What it proves is separation of sessions, not the quality of a review: that the session that gave the verdict wrote
and committed nothing that the hook saw. It does not prove the reviewer read the change, and it can't see a harness
that lets one session drive another, or a session the person forks from the builder's, which starts with a new id and
empty notes (`docs/safety.md`). With one maker's harness only, a high-risk change needs the owner: that is what a
second maker's reviewer or a person is for.

### The gate: `leima land`

`leima land` is the one way a change merges (`crates/leima/src/land.rs`). It acts on the pull request of the branch
checked out, or `--pr <number>`, and merges only when the pull request's head commit has all of these:

- the local branch, the branch on origin and the pull request's head are one commit;
- the branch contains the default branch's tip (one that merges cleanly but lacks it is refused until the tip is merged
  in and checked);
- a full `leima check` stamp for that commit (`leima/passed/<commit>` in the git directory) names the standard's
  commit the default branch has now; when it doesn't and the commit is checked out, `leima land` runs the check first;
- the verdicts and approvals [what a change needs](#when-a-review-counts-in-leima) asks for, counted as `leima status`
  counts them;
- CI passed on the pull request, when the repository has a workflow.

The decision is `land::decide`, a function of those facts as data; `land/here.rs` finds them (git, the stamp, the
verdicts, the forge) and `land::merge` carries the decision out through the `Forge`: by squash where the repository
allows it, else the method it allows, pinned to the commit judged, so a head that moved since is refused by the forge.
When it won't merge, it changes nothing, exits 2 and lists what is missing, each with the command or the person that
supplies it; a refusal that needs the owner's approval also puts `needs-owner` on the pull request.

On a merge, and on a refusal that needs the owner, it keeps one comment on the pull request, found again by its marker
and edited in place (`land/record.rs`): the commit, the standard's commit, the checks, each verdict with its session,
maker and whether it counts, the owner's approvals, and how it merged or what it still needs. Its text is redacted as
Paja's public comments are. A run Mestari lands keeps its own run record too.

Mestari decides by the same function: its turn to land asks `leima::land::decide` on the facts it holds (the commit
Vasara passed on, which it pushes; its reviewers' approvals, each Anthropic's; the person's approval), merges only on
`Merge` and otherwise holds the change for the owner, as above. Its lock, events, waiting and retrying stay its own.

## Review rounds

Review has to converge, or a fresh reviewer finding one more edge case each time keeps a change open forever.

- **At most five rounds.** A change gets at most five build, check and review rounds, since every finding takes a round,
  not only blockers. After the fifth it lands only if the reviewers say `land`; otherwise it is escalated. A round that
  fails on a turn limit (the builder's, or a reviewer's after its one focused retry) counts against the five without a
  verdict. Builder and reviewer limit hits are counted separately: a second round failed by the same kind of step
  escalates. A round that goes back to the builder only because the branch conflicts with the default branch (at the
  catch-up, at the turn to land, a merge the builder left unfinished, which it is still merging in, or CI that GitHub
  didn't run because of a conflict) adds a round to the limit, up to three in all, since the default branch moving on is
  no sign the review isn't converging; past three, a conflict uses up a round like any other. The count holds across a
  resumed run and starts over when the item is answered, as the rounds do, and `paja work show` shows the raised
  limit.
- **Every finding in the change is fixed in it.** A reviewer judges the change against its item. It answers `changes`
  for a blocker (a bug in what the issue asks for, a security hole the change opens, a broken `CLAUDE.md` rule,
  missing tests for the new behaviour, or a design rule the change breaks) and lists every finding beside its
  verdict, marked `blocker`, `bug` (a wrong result in the change), `risk` (a security or data-loss risk, or a missing
  test for behaviour that could break), `design` (a real design improvement in the change that breaks no rule), `nit`
  (style, naming, comment wording, a small refactor) or `outside` (a real bug in code the change doesn't touch);
  anything that is none of these is left out, and so is a nit not worth a round. `comments` is an optional overview.
  Every finding except `outside` goes back to the builder as the next round's feedback, even when the verdict is
  `ReviewVerdict::Land`; the change lands when a round has nothing left to fix, CI is green and, for a high-risk
  change, both reviewers agree. A re-review reads the fix and checks the earlier findings are settled (high risk: the
  whole change). Mestari files no follow-up issue.
- **Reviews hand the fixer a plan, bound by each finding's check.** Each finding is one step of a fix plan:
  `finding` (a title line and the problem), `where` (the path, with a line or function), `check` (a test to add or
  run, or behaviour to observe: how anyone sees the finding is settled) and `fix` (the reviewer's suggested change,
  concrete, but a suggestion). The check is what binds the builder; the fix does not, since the builder has worked in
  the code for a whole session and may see a better change than the reviewer, which read a diff. The schema requires
  `where`, `fix` and `check`, except `fix` on an `outside` finding, and a `changes` verdict names at least one
  `blocker`; a design blocker names the rule broken and the place, and its `fix` is a suggestion like any other.
  Mestari renders the steps as one numbered plan (`1. [blocker] path:line: problem. Check: … Suggested fix: …`); with
  two reviewers each step is marked with its reviewer, and two steps at the same place are both shown, the builder
  making the one change that meets both checks and saying so. The builder settles every finding so that its check
  holds, uses the suggested fix unless it sees a better change that meets the same check, and changes nothing the
  findings don't need, since the re-review reads only the fix. For each step settled another way than suggested, the
  builder's final message ends with a line `Settled: <step> — <what was done and why>` (a `Deviated:` line, which
  builders wrote before, is still read). The re-review gets the same plan (`Prior.blockers`), each step with its
  check, and those `Settled:` lines, and decides per step whether its check holds, not whether the suggested fix was
  made: a step settled another way is not a new finding by that fact alone. It also checks the fix changes nothing
  the findings don't need and adds no problem. With no `Settled:` line to pass on (the builder wrote none, or the run
  stopped and resumed, since the lines are kept only for the run that wrote them), the re-review is only told that
  none were passed on. A high-risk change is reviewed whole by both reviewers every round, so its reviews don't
  receive the plan or the `Settled:` lines. A `changes` verdict with no `blocker` item, as reviews before plans were,
  is one step made from its `comments` (or its summary). Findings keep `where`, `fix` and `check` in the log, left out when
  empty, so older logs still read and resume; the pull request's list of findings shows each with its place and fix.
- **A broken design rule is a blocker.** The rules are Paja's ten design rules (`design.rs`, the rules of
  [`canon.md`](./canon.md) in words that fit any project), which the review prompt carries, and any design rules the
  project's `CLAUDE.md` adds. Paja's rules for agents (one concern per change, no edit to the failing test it fixes, no
  change to `.paja/` or `.github/` to pass, no secrets, errors that say what to do, a slow test the change adds kept out
  of the everyday checks with a quicker one in its place, no hours of machine time on one change, which a reviewer
  judges from what the change and the builder report) are blockers the same way. Paja never writes its rules into a
  project: the builder, the reviewers, both arbiters, the spec writer and the surveyor are each given them in their
  prompts (the arbiters the rules for agents only, the last two the design rules only). Too much structure breaks them
  as surely as too little (an interface nothing else implements, a layer that only passes calls on, an option nobody
  asked for). A design blocker names the rule in its `finding`, the place in the code in `where` and the change that
  settles it in `fix`, so the next round has one thing to fix and review converges; a design opinion that names no rule
  is a `nit` or left out. The reviewer judges only the code the change adds or edits: code already there that breaks a
  rule is `outside`, unless the change makes it worse. A first, full review reads the public surface of each module the
  change touches and the callers of anything it makes public; a re-review still reads only the fix.
- **At the round limit.** An open blocker escalates, as before. Any other finding still open lands with the change,
  recorded as `run.follow_up` (`not filed: round limit`) and listed in the pull request's description, and Posti tells
  the person (`left_findings`), since no issue holds them. An `outside` finding is not fixed here, since one concern
  goes in each pull request: it is recorded (`not filed: outside the change`) and listed in the pull request the same
  way. Each re-reviewer checks the earlier findings in the change as fixes, and sees the earlier `outside` findings
  (also after a red CI) and repeats the ones that still apply. Every review that reads the whole change after an
  earlier one sees them too, such as a high-risk one, one of a fix that merged or rewrote history, and the one after a
  conflict or failed checks at the turn to land. The log keeps them for a resumed run: a round recorded with no `prior`
  as `next.noted`, and a round whose review approved as `noted` (empty when none) and as `approved`, with the findings
  in the change too and the commit it approved, so a run stopped at the turn to land or in the CI wait lands on resume
  without another review while the change is still that commit. A red CI at the round limit escalates, and what the
  change would have landed without is recorded as `not filed: the change did not land`. The
  description goes to `gh` in a file, since ten findings are past Windows' command-line limit, and is cut at GitHub's
  65,536 characters; a reused pull request gets the new round's description (if that edit fails, the landing goes on
  with the old one).
- **The follow-up label stays.** Jono still takes the follow-up issues that are already open, oldest first, and `paja
  triage` still closes duplicates and already-fixed ones. New ones are made only by people. The pull request's
  description is public, so reviewers never copy secrets, environment details or run output into findings, and Mestari
  checks for itself too: before it writes them, it replaces values that start like a known credential (GitHub, GitLab,
  Anthropic and other `sk-` keys, AWS, Slack, npm, PyPI, JSON Web Tokens) or follow `Bearer`, `token`, `password`,
  `secret` or `api_key` (past quotes, backticks, `:`, `=` or `,`, and past a code fence's info string, so the value on
  the fence's next line goes; an info string that isn't a plain language name goes too) with `<redacted>`, the whole
  value including any `.`, `+`, `/` or `=`, and the factory home, the repository and the user's home directory (also as
  `~/...`) with `<factory home>`, `<repository>` and `<home>`, where no letter or digit follows the path. Windows paths
  match in any letter case.
- **Published accounts are redacted the same way.** Each agent step's own account, which `.paja/open` on the default
  branch publishes in the run record (`run.account`, see `architecture.md`), may be read by the same public audience as
  the pull request. Its text goes through the same redaction as escalation questions and the pull request's description
  (credential-shaped values, the factory home, the checkout the agent ran in as `<repository>`, and the user's home,
  mentions made inert, code fences made plain text) before it is recorded, and is then cut at 20,000 characters.
- **The run record is published as one comment.** Mestari posts the item's run record on its pull request right after
  the pull request is opened or reused, edits that same comment at each later round that pushes to it, at escalation and
  after landing, and links it from the pull request's body. An item that escalates or is parked before a pull request
  exists gets the comment on its issue, edited the same way. The comment starts with a hidden marker
  (`<!-- paja-run-record #<n> -->`) and is found again by that marker and by its author, the account `gh` is signed in
  as, so a marker pasted by someone else never makes Paja edit their comment. It is redacted like the accounts above,
  and cut to GitHub's comment limit by dropping the oldest rounds first, saying which. A failed `gh` call is recorded
  as `record.failed` and written to stderr, and never stops a round, an escalation or a landing; a success is
  `record.posted`. `record = off` in `.paja/open` on the default branch turns it off. See `architecture.md`.
- **Published transcripts fail closed.** With `sessions = full`, each agent step's whole transcript is pushed to the
  `paja-records` branch, never to the default branch or the item's branch. Beyond the redaction above it names the
  worktree and the agent's own home, replaces the values of the agent's environment and whole private-key blocks, and
  leaves out the input and result of every call the deny-list hook blocked. It is scanned again afterwards: a
  credential shape still in it, a stream Paja can't read or a path it can't tell keeps it unpublished, with the reason
  in the run record (see `architecture.md`).
- **A re-review judges the fix.** After a round of changes, the next reviewer gets the earlier blockers and reads only
  the diff since the commit that was reviewed, not the whole change again. A round that commits no fix goes back to the
  builder without a review. High-risk changes are the exception: both
  reviewers read the whole change every round, since they must agree on all of it.
- **The reviewer gets the diff in its prompt.** Mestari computes `git diff --stat` and the diff for the scope the
  reviewer judges (`base...HEAD`, or `reviewed..HEAD` for a re-review) at the checked commit, so the reviewer spends no
  turns running git to find the change. Above 60 000 characters the prompt holds the stat and whole files up to the
  cap, and names the files the reviewer must read itself. The issue, answers and diff come first and the role-specific
  text last, so a second reviewer on the same model reuses the cached prefix. Main's `CLAUDE.md` is already in the
  reviewer's system prompt, so the prompt doesn't ask for it again. The reviewer's tools, hook and verdict schema are
  unchanged.
- **A cheaper model only where the review reads less.** The first reviewer of a round runs as the `review` role in
  `.paja/models` (Opus here). The second high-risk reviewer, which reads the whole change as the first does, runs as
  `review-2` (Opus here too, so the stricter gate is no weaker than the first). A normal-risk re-review, which judges
  only the fix against a fixed list of blockers, runs as `re-review` (Sonnet at its default effort here).
- **Each review is a fresh, short session.** Reviewers never share context with the builder or with each other, which
  keeps them independent and keeps each session small.
- **One change lands at a time, on the latest default branch.** A change the reviewers approved waits for the
  repository's turn to land, in the order the changes began to wait, merges in whatever landed meanwhile, and lands
  only if Vasara's checks pass again on that merge. A conflict, or checks that fail there, is a round for the builder
  like any other, and the change then waits again from the back. It holds the turn through the CI wait, which has a
  limit (120 minutes, or `.paja/ci`'s `wait <minutes>`), so one hung CI doesn't hold up every landing in the
  repository. CI still going at the limit, checks that never appear within 30 minutes, or a CI wait GitHub gives no
  answer to is not the builder's to fix: the run lets the turn go and waits again from the back, merging in whatever
  landed meanwhile as before. After the third such wait it asks the person straight away, with Mestari's own brief
  and one recommended answer (wait for CI again); no agent can make GitHub run CI, so the arbiter is skipped.
- **A failed check runs once more before it costs a round.** When one of Vasara's check commands fails and its run
  left the worktree, its index and its commits as they were, Vasara runs that command again on the same commit, then
  the commands after it. Only the failed command is repeated, and only once per judgement: if it fails again, or a
  later command fails, the round goes back to the builder with that second run's output; a run that changed the tree
  is never repeated. This holds for the checks at the turn to land too; a red CI still goes back to the builder. A
  command that passes the second time isn't hidden: Mestari records a `run.problem` of the `checks` step naming the
  command, that it failed once and passed on the same commit, and the end of the first run's output, so it shows in
  the run record, and `paja run --check` warns when the same command keeps coming back (problems count as
  the same by their first line). The round's reviewers are told the same and asked to block the change if it adds or
  touches what failed, or could have caused the failure; otherwise they judge it as usual. The repeat is kept in the
  `run.checked` event too (`repeated`: the command and the end of its first output; absent when nothing was
  repeated), so a resumed run that skips the checks on that commit still tells its reviewers. A check that fails
  every time still stops the change.
- **A full disk is not the builder's to fix.** When the checks fail and the sandbox's disk is full (the output says
  `No space left on device`, `ENOSPC` or `Disk quota exceeded`, or the free space is under `FULL_FLOOR`, 512 MB),
  Vasara prunes what is safe to remove (build directories of gone worktrees and test folders in `/tmp`, in both of which
  nothing changed for an hour) and runs the checks again on the same commit (`world::with_room`, its rules in
  `mestari/decide/disk.rs`). From then on a failure is the disk's only while the disk is read and has less room than
  a build (`BUILD_ROOM`, `still_full`): one that still says the disk is full on a disk with room, or on one that can't
  be read, is the change's (a test that prints those words) and goes to the builder as usual. If the disk is still
  full, the run waits for space, looking every minute (`df` only; the largest directories are measured once, for the
  question below), and runs them again once there is room for a build. None of this is a round or calls the builder, and no check is
  skipped or counted as passed. Each run of the checks keeps its own repeat of a failed command, above: the one for a
  full disk doesn't use it up. After 30 minutes (`WAIT_LIMIT`) the item is parked with a question that names the
  sandbox's largest directories, asked of the person at once (not the arbiter: only they can free the space), and Posti
  tells them once. Their answer resumes the run as any answer to an escalation does.
- **Green CI means every expected check finished.** GitHub lists only the check runs that exist, and a job queued for
  a busy self-hosted runner, or a workflow GitHub hasn't started yet, can be missing from that list when the rest has
  passed. So once every listed check has passed, Paja asks GitHub (`Forge::check_history`, one GraphQL query) which
  checks ran on the pull request's earlier commits and on the last commit of the pull request last merged into the
  default branch, and waits for each of them, by name, to have a finished run on the commit being merged (found by its
  id, not by where GitHub lists it); once they all have, one more watch, which now lists them, says whether they
  passed, so one that ended red after the first watch is a red CI. One that
  hasn't appeared is still going, never passed: the wait goes on, looking again every 30 seconds within the same
  limit, and one still missing at the limit is CI still going, its question naming it. A workflow must therefore
  start its jobs on every pull request (no `paths` filter); a job that has nothing to check passes, as Paja's own CI
  does. A check that no longer runs on the pull request (renamed or removed) is the person's to merge past.
- **A cancelled check never counts as green.** `gh pr checks --watch` ends well when no check failed and none is
  pending, so after it Paja reads each check's bucket (`gh pr checks --json name,bucket,link`) and takes CI for
  passed only when every check passed or was skipped; one still pending, or checks it can't read, is CI that didn't
  report. A failed check is a red CI as before. A cancelled one, with none failed, is CI that didn't finish: not the
  builder's to fix, and Paja starts nothing again itself. It looks at the checks once more a minute later, when that
  fits in the wait, since a person or a newer push may have started them again; still cancelled, the run asks the
  person straight away (the question starts "CI cancelled"), naming the checks, with one recommended answer (push
  again to re-run CI), and the arbiter is skipped. The setup pull request of a run's setup stops the same way, and an
  environment change's cancelled CI is CI that didn't pass.

## Escalate, don't wait

Paja is a software factory: agents decide every technical question, and the person is asked only what is theirs, the
product's intent. A test, a check, CI configuration, a guard file, a merge conflict or a failing build is never on its
own a reason to stop and wait for the person. The person is asked only for a product or domain choice the issue, the
code and the rules leave open, a change to the issue's intent or scope, secrets or credentials, actions outside the
repository, a question that asks for the person's preference, a run of hours of machine time that the issue asks
for, and, at the merge, a change to the safety boundary (an agent never widens its own limits). Everything else is
settled by the arbiter, with a second arbiter where the answer may change a test or a check.

An environment that installs the wrong toolchain is one of those technical questions. When the checks can't run because
`.paja/setup` or the CI workflow installs another version than the project needs, the builder doesn't work around it,
edit those files or ask: it ends its final message with a `PAJA-ENVIRONMENT:` line naming the toolchain and version
the checks need. The run then makes the environment change itself (`Build::Environment` becomes `Then::Environment` in
`decide.rs`). It lands a pull request, so `mestari/environment.rs` and `mestari/environment/change.rs` (which makes it)
are high risk. They sit beside `land`, not in it: they use `boundary` and `arbiter`, which use `land`.

- A read-only environment agent (step role `environment`, on the builder's model) reads the need, the checks' last
  failure, and the default branch's `.paja/setup` and workflows, and proposes a whole new setup script and, for each
  CI toolchain version to change, its workflow, the version as it stands and the new one.
- `environment::edits` keeps the change to `.paja/setup` and version values on lines of `.github/workflows/` that name
  a version; anything else is refused. Paja, never an agent, commits it on the default branch's tip in a scratch
  worktree. The builder's hook and protected names don't change, and a branch's setup script never runs: the sandbox
  runs `.paja/setup` only from the default branch.
- The change is reviewed like a high-risk one, since it edits `.paja/` and `.github/`: two independent reviewers (the
  `review` and `review-2` roles) read its diff cold against the need, and it goes on only when both say `land` with
  nothing to fix in it (`environment::reviewed`). Nothing is pushed before that. Paja then pushes it as
  `paja/environment-<number>`, opens its pull request and waits for its CI.
- Once CI passed, a change that touches no `.paja/boundary` path is merged (`RunReport::Environment`). One that does is
  held at the merge, reviewed and green: the item escalates with reason `environment` and `run.escalated` records the
  pull request, branch, commit and boundary paths (`EnvironmentHeld`). The person is asked only to approve it;
  `approve` merges it on the next run, while its branch is still at that commit and once its CI passed again (an
  `environment-merged` step then marks the approval used), and any other answer goes to the builder.
- Either way the item is queued again, and its next run starts from the default branch with the new toolchain.
- Runs make at most `ENVIRONMENT_CHANGES` (two) environment changes for an item, counted by their `environment`
  steps. After that, and when the agent proposes nothing usable, a reviewer rejects the change, its CI fails or
  doesn't finish in time, or the forge refuses its merge, the arbiter settles it; only Ctrl-C and tampering stop the
  run. The person is never asked to edit files.

When Mestari would escalate an item (a builder's question, a reviewer's `ReviewVerdict::Escalate`, a high-risk split, a
third failed round, a second turn-limit hit; never a change held at the safety boundary, which only the person
answers), it first starts one fresh read-only session of the `arbiter` role in `.paja/models` (the `review` model when there is no line). The arbiter runs under the reviewers' hook and tools, so it
changes no file and writes nothing to GitHub. Its prompt holds the issue, the escalation, what led to it (the reviewers'
verdicts), the diff stat, earlier answers, main's `CLAUDE.md` and Paja's rules for agents, which every answer keeps
(the second arbiter's too), and it returns a `RulingVerdict`.

- **`RulingVerdict::Answer`** is for every technical question an agent can settle from the issue, the diff, the code
  and the repository's rules: a reviewer split, a scope or wording call the rules decide (`Part of` versus `Closes` for
  a bundle issue), a builder question, one more round after a failure that can be retried, how to fix a failing test
  or check, or whether a test, a check or CI configuration should change. Mestari records the
  text as the item's answer, marked `by: arbiter`, queues the item again and comments once on the issue with what was
  decided and why. Posti sends nothing and the issue gets no needs-answer label. `paja work show` says
  `answered by arbiter`, and `paja work answer N "..."` overrides the answer until the item runs again; the later answer
  comes last in the agents' prompts.
- **`RulingVerdict::Escalate`** goes to the person as before, but the arbiter's question replaces the raw one: what is
  undecided, two to four options and a recommendation, so one line answers it. The arbiter also writes the item's
  **brief**, four parts for someone who hasn't followed the run: `about` (what the item is), `happened` (what the rounds
  did and why it couldn't settle it), `decision` (what is undecided and why it is the person's) and `options`, each an
  answer the person can send as it is, with `recommended` (counted from 0 in the brief) and `why`. The brief rides on
  the escalation's `work.status` event and is the item's `brief` in `paja work show` and `work_list` until the item's
  status changes.
- **A second arbiter, not the person, for tests and checks.** An answer that may change a test or a check is a
  technical call, so agents make it, with a second look as a high-risk change gets a second reviewer: a second fresh
  read-only `arbiter` session reads the escalation, the first answer, its reasons and why it gets a second look, and
  its ruling stands. It keeps the first answer word for word when it is right, gives a better one of its own, or
  escalates only when the question is the person's (below). A test changes only where the behaviour it pins changes as
  the issue asks, or where it is wrong; never to let a change pass that breaks what the issue or the existing behaviour
  needs. Mestari asks for the second look, in code, when any of these holds; each errs toward one more session, never
  toward the person:
  - the change touches a file of the standard (`checks`, `quick`, `structure`, `protected`, `high-risk`, `boundary`
    or `commands`, in `.leima/` or `.paja/`), `.paja/models`, the deny-list hook or anything under
    `.github/workflows/` (except lines only added to the high-risk list: its lines are path prefixes, so an added one
    only makes more of the code need two reviewers);
  - the arbiter didn't give its own `weakens_a_check` flag as `false`;
  - weakening phrases (relax the test, skip the check, drop the assert and the like) in the question, the reviewers'
    summaries or the answer. In the answer any mention counts, even a denial. The question and the summaries are
    written by reviewers, so a closing sentence that says word for word, with only letters, apostrophes and a final
    `.` or `!`, that the change weakens no check ("It doesn't weaken any check.") is left out of them first; anything
    more still counts;
  - a guard file or rule named in the question itself (Paja's framing, or the builder's or a reviewer's escalation
    question) or in the answer, but not in the reviewers' summaries or in what a question quotes;
  - in the answer alone, markers of a changed test or a skipped check (`#[ignore`, `--skip`, `.skip(`, an expected
    value, a snapshot, the CI config), any test file or test code, and a command of the standard's checks with arguments in an
    answer that also has a word for not running something.

  Who may land a change to the files that set what an agent may do is not the arbiters' question: that is the safety
  boundary's, which holds such a change for the person at its merge whatever the arbiters answered.
- **Never to the person, enforced in code:** an answer is overruled only when the arbiter
  already answered the same question on this item (word for word, ignoring surrounding white space: this stops a
  repeat of Paja's own escalations, such as a second turn limit; a reviewer or builder that rewords its question gets a
  new answer, and the three-answer cap is what bounds that), when it already gave the item three answers (so an item
  that keeps escalating with new questions reaches the person; a person's answers count toward neither limit), when the
  answer is empty, or when a second arbiter was needed and couldn't run or gave no usable verdict. These are loop
  breakers and failures, not judgements about what the answer says. The arbiter answered, so the question is technical,
  and a technical question never reaches the person: the item is set `waiting` (the run reports `outcome: waiting`
  with `why`), its worktree is freed and its branch kept, and the note says the question, the arbiter's answer and the
  reason, so whoever fixes what keeps it stuck queues it again with `paja work set N queued`. Nobody is asked and no
  Posti notice goes out; `run.arbitrated` shows `verdict: answer` with the `answer` and `overruled`, and no
  `question`.
- An arbiter that can't run or gives no usable verdict leaves the escalation as it was, and Mestari writes the brief
  from what it knows: the issue's title and first paragraph, what led to the question, and the question, with no
  options. Five landing problems skip the arbiter and get Mestari's brief: a repository with no merge method Paja can
  use (a setting only a person can change), CI that is still late after three waits, CI whose checks were
  cancelled, and a merge GitHub refuses or that
  no longer merges, found after the worktree was freed for the merge, which leaves the arbiter nothing to read. A merge
  that no longer merges offers its one answer, to try again, as the recommended option. A second usage limit with no
  reset time skips the arbiter (it would hit the same limit); its brief offers the one answer, that the window has
  reset. An error Mestari can't fix fails the run rather than escalating.

Each pass is recorded as `run.arbitrated` (`number`, `verdict` (a `RulingVerdict`), `answer` or `question`, `model`,
`overruled` when Mestari overruled an answer, and the arbiter's step under `steps`, two when a second arbiter read the
answer, which `paja usage` counts as its own role). With a second arbiter, `verdict`, `answer` and `question` are the
second one's, and the arbiter's account in the run record holds both, the second under `## Second arbiter`. With
`sessions = full`, the second arbiter's transcript is `records/N/R-arbiter-2.md` (its header says `- Reviewer: 2`: the seat reuses the reviewer fields). A run stopped
(Ctrl-C) during the second arbiter still records `run.arbitrated` with the first one's step before it stops; that
event shows `verdict: escalate` with the raw question and `overruled` "the second arbiter was stopped", though nobody
was asked. The prompts say
that the repository's own rules on tests hold over theirs: where CLAUDE.md keeps a failing test out of the change that
fixes it, the answer fixes the code, not the test.

The person can talk an escalated item's question through with Mestari before answering: `paja work discuss N "..."`
or the MCP tool `work_discuss`. Each message is one fresh read-only session on the arbiter's model and tools, in a
checkout of the default branch of its own that is removed after; it sees the issue,
the answers so far, the brief, the item's latest five rounds, the change on the item's kept branch and the talk so far.
Mestari replies in plain words, and when the person says what Paja should do it also writes that as the `answer` to the
question. It never sends it: the person confirms it with `paja work answer`. Each
exchange is recorded as `work.discussed` (`said`, `reply`, `answer`, `model` and the step under `steps`, which `paja
usage` counts with the arbiter's role) and is the item's `talk` until its next status change, so an answer ends it. Only
one reply about an item runs at a time, and one that returns after the item was answered or escalated again is not kept.
A message Mestari gives no reply to, or whose reply isn't kept, is recorded with `failed: true`: its spend counts, and
it joins no talk.

## When a person is asked

A person hears about a chunk only through Posti, after the arbiters have had their look, and only when:

- the question is theirs: a product or domain choice the issue leaves open, a change to the issue's intent or scope,
  secrets or credentials, actions outside the repository, or their own preference;
- an approved change touches the safety boundary, which waits for them at its merge;
- something only a person can change stops the landing (a repository setting, a merge GitHub refuses), or an agent
  that had to judge couldn't run.

Weakening a check (loosening a rule, dropping a scenario, editing a failing test) is not on that list: it is a
technical call the arbiters make, with a second arbiter's look, and the reviewers judge the change that follows. Nor is
an item that keeps escalating technical questions past the arbiter's limits: it waits, with a note, instead of asking
the person a question the arbiter could answer.

## Rollout

The high-risk gate first runs in observe mode: it records what it would land, and an independent audit checks those
verdicts. It starts landing for real once its verdicts match the audit. Until Paja's own reviewer runs (build step 3),
Claude reviews and lands the hand-built seed pull requests under these same rules.
