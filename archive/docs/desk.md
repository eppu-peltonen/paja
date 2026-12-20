# Paja Desk (archived)

Paja Desk is archived: kept as it was in [`archive/desk`](../desk), no longer built, released or maintained (see
[`archive/README.md`](../README.md)). This page holds the parts of Paja's user docs that were about Desk, as they
stood when it moved: the Paja Desk section of `docs/setup.md`, its part of Starting a new project, the Desk rules of
`CLAUDE.md`, and the step of `docs/troubleshooting.md` that uninstalls it. Its design system is
[`design/desk.md`](./design/desk.md). Links into Paja's docs point at `docs/` at the repository's root; the installers it names are on the
[v0.11.0 release](https://github.com/eppu-peltonen/paja/releases/tag/v0.11.0), the last that shipped them.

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
project** (see [Starting a new project](../../docs/setup.md#starting-a-new-project)). For a local project with no GitHub remote yet, also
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
  [`troubleshooting.md`](../../docs/troubleshooting.md)).
- **Notifications:** desktop notifications `auto` (only when `paja` runs in a terminal), `desktop` (always, so runs
  Desk starts show them too) or `off`, and a push URL for your phone (see
  [Notifications](../../docs/setup.md#notifications)). The push URL is kept in Paja's event log, so it can't hold a
  password.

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

Since the move, the archive is its own workspace: run it with `--manifest-path archive/Cargo.toml` (see
[`archive/README.md`](../README.md)).

## New project

From `docs/setup.md`, Starting a new project. Desk's Repositories listed the projects `paja project unconnected`
returns: one not on GitHub yet marked Not on GitHub, with Connect to GitHub, which puts its folder in Add a repository
so Add connects it; one connected but not added marked Not added, with Add to Repositories, which puts its folder there
for Add.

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

## Desk rules

From `CLAUDE.md`, the Desk rules: what every change to Paja Desk's screen (`desk/ui/`) kept; the detail is in
[`design/desk.md`](./design/desk.md).

1. **Tokens only**, so the look changes in one place: every colour, type size and spacing comes from
   `desk/ui/tokens.css`, with no raw value and no token of Paja's own; `.paja/structure` holds it.
2. **Components from the doc only**, so every page reads the same: use a component as `docs/design/desk.md` writes
   it; one that isn't there is added to the doc, from Carbon, in the same pull request first. Never a one-off style.
3. **One primary action per view**, so the next step is never in doubt: at most one in a page and one in a dialog.
   The header's run button belongs to the shell and isn't counted against the page's.
4. **Colour means state or action**, so a colour always tells the person something: the support colours for state,
   the interactive colour for action, never decoration.
5. **A control goes in the region the doc gives its kind**, so the person finds it where they found the last one.
6. **The doc changes with Desk**: a change to how Desk looks or is laid out updates `docs/design/desk.md` in the same
   pull request, so the doc stays what the next change is built from.

The structure rules that held the first of them are kept in [`archive/desk/structure-rules`](../desk/structure-rules).

## Uninstalling Paja Desk

From `docs/troubleshooting.md`, Uninstalling: remove Paja Desk by uninstalling the app, called **Paja** (Paja Desk up
to 0.6.0), the way your system uninstalls apps.
