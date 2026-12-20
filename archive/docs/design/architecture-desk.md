# Paja Desk in the architecture (archived)

The Paja Desk section of `docs/design/architecture.md` as it stood when Desk moved to `archive/desk`, with the
paragraph on its installers. Paths are the repository's from before the move (`desk/` is now `archive/desk/`,
`desk.md` is [`desk.md`](./desk.md) here), and CI no longer has the `desk` job it names (it is kept in
`archive/ci/`). Links into the rest of the architecture point at `docs/design/architecture.md`.

## Paja Desk

Paja Desk (`desk/`, the `paja-desk` crate) is a Tauri 2 desktop app: a native window (WebView2 on Windows, WebKitGTK on
Linux) with a plain HTML, CSS and JavaScript front end in `desk/ui/`, so `cargo build -p paja-desk` builds all of it
with no npm step. Its Rust side depends on the `paja` crate and calls the same library functions as the CLI and the MCP
server, in-process, through Tauri commands that return the JSON `paja --json` prints: it is another door to the one
core. Desk keeps no state of its own. Everything it shows comes from replaying `$PAJA_HOME`'s event log, and any write
it makes later goes through the core and holds the home lock. The HTTP API, so Desk's view reaches a phone, comes after
v0.1.

The window opens at 1440×900 (the screen's size when that is smaller; `desk/tauri.conf.json` and `fit_window`), is
resizable, and is one screen with no window scroll above Carbon's large breakpoint (1056px): each region sizes to the
window and scrolls inside itself. It follows Carbon's UI shell, four regions whose rules are in
[`desk.md`](./desk.md) (Where things go): a header, a side navigation on the left, the page, and a side panel on the
right. It shows one repository at a time, or all of them: the repository switcher in the header picks one, or, when
Desk knows more than one, `all repositories`. With all, the board, the tiles, the header and the side panel add the
repositories up (`pool_board` of each, merged in `view.js`: every card names its repository, the columns, counts and
spend are sums, done is the newest 30 of all, and factories and feed lines name their repository); the Factory, Runs
and Events views, which show one repository's factory, are unavailable, and so are Start and Stop, until one is picked.
The navigation opens one page at a time beside the side panel: on top the views, **Board** (the default),
**Factory** (the factory, workers and next boxes), **Runs** and **Events**; at the bottom **Repositories** and
**Settings**, which are pages too. Under 1056px wide the navigation folds to its icons and the side panel moves under
the page. Each region of a view has its title above a body that scrolls inside itself, with no frame.

- **Header.** The product name, the repository switcher, the factory's status (`running`, `paused` or `stopped`), and the
  workers on an item of all it has (`1/4 working`, from `pool_board`); then the actions: `New work`, then `Start` (keep running, with
  the workers the factory keeps; or `Stop now` and `Stop after this step` while Desk's own factory runs, only `Stop now` once
  a stop after this step was asked; `Stop now` asks once, naming what it cuts off), in one row that never wraps. Which
  buttons show is `view.js`'s `barButtons`; their kinds and order are in [`desk.md`](./desk.md). Dialogs close on
  Escape or a click outside.
- **Page.** Above every page's title, inline notifications, stacked and pushing the page down: the core's error
  (with the text the CLI prints; an action's error can be dismissed, a refresh's goes with the next good refresh),
  `Needs you` while any item waits for the person (the first item and its question in one line, how many with more,
  and Open, which opens that item's card), a version mismatch and a usage pause (with Check usage now). Under the
  title of Board and Factory, figure tiles from `pool_board`: Needs you, Running, Ready, Landed today (the done cards
  landed on today's UTC day; `30+` when every done card the board returns landed today and there are more) and Spend
  today with yesterday's.
- **Board**: five columns, Backlog, Ready, Needs you (its heading marked with the warning colour and icon while it
  holds any), Running and Done, each a heading with its count over its cards. Every state Desk shows, here and in
  every view, is a status indicator from one vocabulary (`view.js`'s `status`: running, waiting, needs you, landed,
  failed, stopped, paused, each with a colour, an icon and a word; [`desk.md`](./desk.md), Status). A card, in a
  fixed order: the item's tag (linking to its issue), its risk and label tags (high risk, follow-up, blocked) and its
  status; its title, wrapped to three lines (the card's detail has all of it); a facts line with what applies of the
  stage and round and the worker (or `its own run`), what holds a backlog item back, what it spent in dollars and
  tokens, and how long a done item took; and for a running item the stage bar (one segment per stage, in the colour of
  its state's status, each named with its round in its tooltip, the bar named for a screen reader by where the run
  is). Done is a group that folds, newest first, saying how many of all it shows. A column with no card says what
  would appear in it. Clicking a card, or Enter while it has the focus, opens its detail in a dialog: the whole title,
  the stage bar, for an escalated item what it asks of the person (below), and the item's run view.
- **Side panel**, beside every page (under it in a narrow window), folded to its button and opened again by it:
  **spend** (today and yesterday in dollars, tokens in and out, then each usage
  window the latest step reported with how much is used, a bar, the limit Paja stops at (the repository's Kaava
  `limits`: the setting, else its `.paja/models` line, else the default; with all repositories shown, only a limit set
  in Settings, since the repositories' files may differ), amber and `at the limit` at or over it, and when it resets),
  **Workers**, with how many are up of all (each worker: its status, running, waiting while idle or stopped while
  down, the item and stage it is on, and twelve marks of the last hour, tall and green where it worked) and
  **Activity** (the feed, one line each: time, the item's tag and the change, its state before in words and the status
  after: `waiting → running`, `running → needs you`, `new → waiting`).

- **Runs**: two compact data tables, each row opening the item's detail from its first cell: the latest items that
  left a worker with their outcome as a status (`landed`, `needs you` for the core's `held`, `waiting` for one set
  waiting since, `failed` for an error) and how long ago, then the landed items with how long each took, what it
  spent and how long ago it landed.
- **Factory**: one station per part, in the order work flows, each a tile with its name, the count it holds as its
  number, what it does in a few words and the items it holds now, as tags with a line each: **Jono** (the queued items;
  items set `waiting` under them with what they wait for), **Ahjo** (the repository's environments from `pool_status`'s
  `envs`, with their port blocks), **Mestari** (workers building, fixing or landing, and what the agent does),
  **Vasara** (workers in checks or review, with which reviewer of how many reads the diff, and workers waiting for CI),
  **Posti** (the items that need the person, with the first line of each question; the needs-you status while above 0)
  and **Main** (`landed_last_day`, the items landed in the last 24 hours, and the last one); a station with nothing in
  it says what would appear there. At the bottom of the view, under the workers and next regions and below the fold, the
  **Kaava** region says what every agent works from and why: the default branch's commit, the files on it grouped by
  what they do for a run (what agents are told, what a change must pass, how work comes in and goes out), each as a
  count in plain words with the file's name, the model of each role, and, for the files that aren't there, what Paja's
  defaults set and what there is none of, from `paja kaava` (read when the repository changes, after a landing, and at
  most every five minutes, since it asks git and `gh`). A worker's part comes from its stage: `starting` is Ahjo,
  `build` and `land` are Mestari, `checks`, `review` and the `ci` step of `land` are Vasara. The events strip has a line
  for each `pool.admitted` (the worker and its files, or, for a failed plan, that its files are unknown and why) and
  each worker that ended on an error (`failed`, with the error). An event's part: `pool.admitted` is Jono, a `run.step`
  of checks, CI or a reviewer and `run.round` are Vasara, `run.escalated` is Posti, the rest Mestari. The stations,
  workers and next regions fill the view's height; the stations region is as tall as its stations up to 40% of it, past
  that its stations scroll inside it, and the rest is split equally between the workers and next regions; the view
  scrolls down to Kaava. A handle on each border between the view's three regions can be dragged to move height between
  the two regions beside it, moved with Up and Down when it has focus, or double-clicked to put back the default layout;
  no region goes below its title and about two lines, and the regions keep their shares when the window is resized.
- **Workers**, titled Workers with how many are busy of all and merging: a compact data table, a row per worker the
  factory keeps, with the columns item (the item's tag: a glyph and its number on its colour, opening the item's detail),
  title (cut with an ellipsis, with the files the worker
  holds under it: its plan's, and any its checked rounds edited, or, for a failed plan, `files unknown, runs alone`),
  status, part (the factory part holding it), doing (what it goes through, in plain words: `builder writes the change`,
  `reviewer 2 of 2 reads the diff`, `waits for CI`), round (`first`, `rework 1`, ...), review (the reviewers' verdicts
  while in review, one mark each), step and active (clocks for the step and the worker), tokens and cost (with a `+`
  while a running agent's cost isn't known yet), and a `−` that removes a worker. The worker holding the turn to land and
  those waiting for it say `merging`. An idle worker, and every worker while the factory is stopped, is `waiting`. Under the
  rows `Add a worker` adds one; both call `pool_workers` with one more or less (a running factory reads it on its next tick,
  a stopped one starts with it); busy workers beyond the count finish their item first, and the region says the factory is
  shrinking by that many (the core closes whichever worker frees first, so no row is named). The core's refusal (0 to 32
  workers) shows as the error notification. Clicking a row opens the item's card detail.
- **Next**, in the factory view, titled Next with how many are ready: the ready items (`ready`, waiting only for a free worker) with
  their files, then, dimmed, the items waiting for another reason and that reason, including items set `waiting` with
  what they wait for (from `factory status`; they never show under needs you).
- **Needs you**, in an escalated card's detail, on its Question tab under a line that says Paja needs the person's
  decision: the brief (what the item is, what happened, the decision), the raw question behind `Show the raw
  question`, the options as a radio group with the recommended one marked with why, and the answer field, which a
  picked option fills and the person may edit (the text survives refreshes); Send answer and requeue sends it. The
  talk with Mestari is the Talk with Mestari tab; its Use this answer fills the answer field. An item with no brief
  shows its full question. Escalated items whose issue is closed sit in a folded `Closed issues` group under the needs
  you column and open the same way (they aren't counted as needing the person). Nothing the person needs to read is
  cut. After an answer the card stays open and shows the item back in the queue.
- **Events**, the events view, with Desk's version and its `paja` beside its title: a compact data table of the
  newest `pool.*` and `run.*` events, newest at the bottom (kept scrolled there unless the person scrolled up), with
  time, the part that did it (`Jono` admits, `Vasara` checks and reviews and ends
  rounds, `Posti` asks the person, `Mestari` the rest), what happened (`admitted`, `step`, `round`, `landed`, `needs
  you`, `workers`), the item's tag and the detail.

Everything comes from `pool_status`, `pool_board`, `pool_events`, `work_list`, `repos`, `work_run` and `kaava` (and
`settings`, every minute, for the limits), read again every two seconds and whenever `events.jsonl` changes (polling
its size and time); only the open view is drawn. The commands run off the window's thread, and a refresh that finishes
late never draws over a newer one. Desk holds only the picked repository, the open page, card and dialog, whether done
is folded, the answers being typed, and the factory view's region sizes once the person drags them, only while the
window is open. The one thing it keeps across restarts is whether the side panel is folded, in the webview's
`localStorage`: how the window looks, never Paja's state, which stays in the event log. Numbers are monospace, right aligned and fixed width; durations read `7m 13s`
and tokens `2.6M`; each item number has a colour and a glyph picked from it. The screen is dark whatever the system's
theme. Keys `b`, `f`, `e` and `s` (the board, factory, events and settings pages), `n` (new work), `+` (add a worker)
and `y` (the first card that needs the person) do nothing while a text box has focus or a modal is open; Escape
closes a card or modal. What finished (filed, saved, added, answered) is a toast in the top right; what failed is an
inline error notification in the modal or page where it happened (`docs/design/desk.md`, Notifications). What is computed from the core's JSON (durations, token counts, file lists, colour tags and
glyphs, the workers, columns, tiles and notifications, the card and spend lines, the windows against the limits, the activity and
feed lines) is plain functions in `desk/ui/view.js`, tested by `desk/ui/view.test.js` under Node, which a test of
`cargo test -p paja-desk` runs (it is skipped, saying so, where Node isn't installed; CI's runners have it).

A card's run view is filled by `mestari::live` from the item's latest `run.started` on: the run's
environment, the round of three, the step it is in (role and model) with a clock since its `run.step`, each finished
round's verdict and what every step spent (tokens, cost, turns, time, from `run.round`), and the pull request once
`run.step` names it. The view is read again on every refresh, since a run that is killed writes no event. An active item that no `paja run` holds (its
`runs/<repo>@<number>.lock` is free or missing) shows as interrupted, not running; checking tries that lock and lets go
of it at once, without creating it, holding the home lock that `paja run` claims items under, so a claim never meets it.
A claim since the latest `run.started` means that run's steps aren't the current ones: a new `paja run` that hasn't
started yet shows an empty view, and an item claimed by hand (`paja work claim`, which no run resumes) shows as
claimed, unless a `paja run` holds the item: then only a run's own claim counts, so a hand claim under the run
that holds the item keeps that run's steps in the view. `paja work show` and its MCP tool add the same view as `run`
for an active item.

The person's two jobs are answering and writing work, and Desk does both through the core: an escalated item has a
talk box that calls `mestari::discuss` (as `paja work discuss`, with "Use this answer" on an answer Mestari offers) and an
answer box that calls `jono::answer` (as `paja work answer`: it records `work.answered`, queues the item and posts the
answer on the issue), and "New work" takes a repository, a title and a body, offers Write spec (`mestari::draft`, as
`paja work draft`, which replaces the words in the form with the drafted spec to edit; Write spec on a drafted spec
writes it again from the words quoted under its "Asked for as:", and the form is held while Claude writes), shows them
for approval, then calls `jono::file` (as `paja work file`: an issue with the work label). Both run where `gh` finds
the repository: the newest checkout Paja synced in or made an environment from for it that `gh` still names as that
repository (`jono::known_checkouts`, newest first, from the log's `work.checkout` and `env.created`
events, each folder once in its newest spelling; each sync records `work.checkout` with its checkout's top level, the nearest folder holding `.git` (its path's `..` parts folded first), when it
is another folder than the last one, and skips a path that isn't UTF-8; Desk asks `gh` about the newest three at most), else the directory Desk
started in when it is a checkout of that repository, else an error that says where to start. The repository list
shows the checkout by the same lookup, with each `gh` call limited to 10 s. When `gh` fails (offline, signed out,
rate-limited, timed out) rather than naming another repository, the row keeps the newest remembered checkout and
carries the error in `checkout_error`, which the window shows beside the path. Desk reuses a repository's answer for
30 s as long as its remembered checkouts are the same, so the refreshing window doesn't ask `gh` on every tick. The
person's text stays in the window across refreshes and errors. Desk's Tauri permissions
(`desk/capabilities/`, `desk/tauri.conf.json`) are high risk: the window may listen for Desk's events and open
`https://github.com/` links, nothing else.

Desk also starts and stops runs (`desk/src/runs.rs`). It lists every repository with a work item or a `work.checkout`
that the person didn't remove (`repo_remove`, as `paja repo remove`),
adds one by syncing in a checkout folder the person names, and shows `mestari::ready::check` for it. A run is the
installed `paja` as a child process (`paja run --once --yes` or `paja run --every <check-every>`, the setting's minutes,
5 by default, with `--stop-on-stdin`) in the repository's
checkout, so it is the CLI's run with its own lock and hook. "Stop after this step" and "Stop now" write `stop` and
`stop now` to its stdin; after "Stop now" Desk ends a `paja` still going 15 seconds later, with every process it started
(`platform::kill_with_descendants`: `taskkill /T` on Windows; on Unix it freezes the tree top down with `SIGSTOP`, found
with `ps`, and then kills it bottom up; a process already reparented away is out of reach), since a run's agents and
checks are in process groups of their own. The run's output goes to `desk/<owner>@<name>.log` in the home, not to a
pipe, so a run left going when Desk closes still has somewhere to write; Desk shows its end. Desk refuses to start a run
while `paja run --check` has a failing check, while its own run of the repository is going, while the repository's run
marker is held (a `paja run` started from a terminal, even one sleeping between items of `--every` or still starting,
which holds no item's run lock), or while any active item's run lock is held, probing the item locks under the home lock
as the run view does. Closing the window while Desk's runs are going asks whether to stop them or leave them running;
stopping sends each `stop now` and waits for them to end before Desk exits, ending a `paja` still going after the same
15 seconds the same way, so none is left stuck. The log file holds output only, never state.

The workers, panel and activity are the repository's factory, read from `pool::status` (workers with their item, stage, step,
round, reviewers' verdicts, time in step and on the worker, spend and admitted files; the worker landing and the merging
queue; what waits and why; what left a worker; since the factory started, its spend, landings, ready items and items held for
an answer) and the repository's newest `pool.*` and `run.*` events. Its worker count calls `pool::workers` (as `paja factory
workers`). `Start` runs `paja run --every <check-every> --workers N` with the worker count the factory keeps, the same way as a
run, and Desk refuses it while a factory already runs for the repository. The view keeps nothing of its own: everything it
shows is the event log's.

Desk is a workspace member but not a default one, since it needs the webview's development files to build (WebKitGTK
on Linux): plain `cargo build` and `cargo test` cover the core, and CI's `desk` job runs fmt, clippy and the tests
for `-p paja-desk` on Windows and Linux.

Each `v*` release also builds Desk's installers with Tauri's bundler (the `desk` job in `release.yml`): NSIS on Windows,
an AppImage and a deb on Linux, unsigned for now (no macOS builds). The installer carries the `paja` built from the same
commit as a Tauri sidecar (`desk/tauri.bundle.json`, which only the release build merges in, names
`desk/binaries/paja-<target>`), next to `paja-desk`: in the install folder on Windows, which the NSIS hooks in
`desk/installer.nsh` put on the user's `PATH`, and in `/usr/bin` from the deb. The installed app is named "Paja"
(`productName`: the install folder, the Start menu shortcut, the uninstall entry, the desktop entry and the installers'
names); its executable stays `paja-desk`, so it never clashes with `paja.exe` in the same folder, and its identifier
stays `paja.desk`, so its data folder survives the rename. Up to 0.6.0 the product was "Paja Desk": the NSIS hook
before installing says so (unless silent or passive), runs that install's uninstaller silently, which closes the old
app and takes its folder off `PATH`, and stops the install if that fails; the deb conflicts with and replaces the
`paja-desk` package. Either way an upgrade leaves one install. Desk's activity strip header runs that
`paja` (next to its own executable, else on `PATH`) with `--json --version`, shows its full path (a bare name is looked
up on `PATH`), and warns when its version differs from Desk's; a test keeps `desk/tauri.conf.json`, Desk's crate and the
core's crate at one version.
