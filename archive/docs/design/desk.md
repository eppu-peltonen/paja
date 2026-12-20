# Paja Desk's design system

Part of Kaava. [`canon.md`](../../../docs/design/canon.md) says how code is shaped; this file says how Paja Desk looks and where its
parts go. The builder follows it for every change under `desk/ui/`, and the reviewers hold each change to it: a change
that breaks a rule here is a blocker, named with its place and its fix. `CLAUDE.md`'s "Desk rules" are the short form;
this file is the detail, and everything an agent needs is in it, so nothing has to be looked up elsewhere.

## The system

Paja Desk follows the **Carbon Design System**, in its **Gray 100** theme, the darkest of Carbon's four. Desk takes
Carbon's tokens (its named values for colour, type, spacing and size), its type styles and the rules below. It does
not use Carbon's component library or any of its JavaScript: Desk stays plain HTML, CSS and JavaScript, and builds
each component from the tokens as this file describes it.

- `desk/ui/tokens.css` declares the tokens as CSS custom properties under Carbon's own names (`--cds-<name>`), and
  loads the fonts. It is loaded before `desk.css`. Its values are copied from `desk/carbon/gray-100.json`, which holds
  the values read from Carbon's published packages and names their releases; a token's value is never typed by hand.
- `desk/ui/desk.css` styles the screen and uses only tokens: no colour, font size, line height, padding, margin or gap
  of its own. Where a value has no exact token, the nearest token is used; a token of Paja's own is never added.
- `desk/ui/fonts/` bundles IBM Plex Sans and IBM Plex Mono as WOFF2, with their licence (`OFL.txt`). Desk fetches
  nothing at run time: its content security policy allows only the app's own files.

`.paja/structure` holds the mechanical part as a ratchet at zero: in `desk/ui/*.css` other than `tokens.css`, no raw
colour (hex, `rgb(`, `hsl(`), no raw font size and no pixel length in a padding, margin or gap; in `desk/ui/*.html`
and `desk/ui/*.js`, no `style` attribute and no write to an element's `.style`. It also holds, at the count `main`
has, every text colour from the support or error tokens (`color: var(--cds-support-…)` or `var(--cds-text-error)`)
outside `tokens.css`: a state shows through the status indicator or a notification (see Status), never as coloured
text. And it holds, at the count `main` has, every pixel width or height (`width`, `height` and their `min-` and
`max-`), every pixel grid track (`grid-template-rows`, `grid-template-columns`, `grid-auto-rows`,
`grid-auto-columns`), every pixel offset (`top`, `right`, `bottom`, `left`, `inset`) and every `filter` outside
`tokens.css`: a size comes from the spacing scale or a size token, and a colour
never comes from a filter. The sizes this document sets in pixels (the 5px meter and stage bars, the 16px navigation
icon, the visually-hidden 1px) are inherited.

## Tokens by role

Use a token for what it is for, not for its value: two tokens with the same value today can differ in another theme,
and a reader learns what the colour means from its name.

### Colour

| Token | For |
| --- | --- |
| `background` | The window behind everything. |
| `background-hover`, `background-active`, `background-selected` | A row or a ghost button on `background`, under the pointer, pressed, or selected (the open navigation entry). |
| `layer-01`, `layer-02`, `layer-03` | Surfaces stacked on the background: a card, tile or table row on `background` is `layer-01`; something on `layer-01` is `layer-02` (a tag, a table's header row). Also the empty track of a meter or a stage bar (`layer-02`). |
| `layer-hover-01`, `layer-hover-02` | A clickable row or card on that layer under the pointer. |
| `field-01`, `field-02` | An input, text area or select on `background` (`01`) or on `layer-01` (`02`); `field-hover-01` under the pointer. |
| `overlay` | Behind an open dialog. |
| `text-primary` | Body text, titles, figures. |
| `text-secondary` | Labels, section headings, the names beside values, a card's facts, an empty state's line. |
| `text-helper` | Text that explains or annotates: times, counts, file lists, dimmed rows. |
| `text-placeholder` | A field's placeholder. |
| `text-error` | Text that reports an error. |
| `text-on-color` | Text on a filled colour: a primary button, an item tag. |
| `text-inverse` | Text on a light fill (`support-warning` behind a badge). |
| `text-disabled` | Text of a control that can't be used. |
| `border-subtle-00`, `border-subtle-01` | Dividers between rows (`00`), the edges of fields and the rule under a board column's heading (`01`). |
| `border-strong-01` | An edge that has to read clearly, such as a field that must be noticed; the bars of a trend. |
| `border-interactive` | The edge of the open navigation entry, and anything under the pointer that can be clicked or dragged. |
| `border-disabled` | The edge of a control that can't be used. |
| `link-primary`, `link-primary-hover` | A link, and the text of a ghost button. |
| `interactive` | The colour of action where no narrower token fits. |
| `focus` | The keyboard focus outline. |
| `support-error` | State: failed, refused. A failed stage. The high-risk tag's edge. |
| `support-success` | State: landed, passed. A done stage. |
| `support-warning` | State: needs you, paused, stopping, near a limit. The blocked tag's edge. |
| `support-info` | State: running, in progress, or information to notice (a recommendation). |
| `status-gray` | State: waiting or stopped. The follow-up tag's edge. |
| `button-primary` (`-hover`, `-active`) | The fill of the view's one primary button. |
| `button-secondary` (`-hover`, `-active`) | The fill of a secondary button. |
| `button-danger-primary`, `button-danger-hover`, `button-danger-active` | The fill of a danger button: an action that ends running work or removes something. |
| `button-disabled` | The fill of a filled button that can't be used. |
| `button-tertiary` (`-hover`, `-active`) | Not used: Desk has no tertiary button. |

**Item tags** are the one exception to "colour means state or action": an item's colour is data that tells one work
item from another everywhere on the screen. Their palette is a named block of `tokens.css` (`--item-tag-0` to
`--item-tag-15`, and `--item-tag-edge`, a light edge that keeps a dark tag visible), and an item gets its colour as a
class (`tag-c0` to `tag-c15`) that `view.js`'s `colourTag` picks from its number. The palette is used for nothing
else.

### Spacing

Carbon's spacing scale, every step a multiple of 2px and the main steps of 8px:

| Token | Size | For |
| --- | --- | --- |
| `spacing-01` | 2px | Between the parts of one small thing: tick marks, stage segments, a label's line under a title. |
| `spacing-02` | 4px | Inside a compact control or tag; between a row's lines. |
| `spacing-03` | 8px | Inside a tag, a button; between controls in a row. |
| `spacing-04` | 12px | Inside a card and a table cell; between regions and columns; the page's edges. |
| `spacing-05` | 16px | Between groups; inside a dialog. |
| `spacing-06` to `spacing-09` | 24px to 48px | Between regions and large blocks. |

### Type

One interface font, **IBM Plex Sans**, and **IBM Plex Mono** only for code-like text: code, commit hashes, paths, file
lists, item numbers in tags, and numbers in figures and tables (with tabular figures). A mono span (`num`, `mono`,
`code`) sets only the family and takes the type size of the text it sits in: a time in a `label-01` feed line is
12px; a block of code (`pre`) sets `code-02` itself. A line that is a sentence is sans even where the same place
holds code-like text at other times (a ready item's "files not planned yet"). Weights are regular (400) and semibold
(600); `font-weight-regular` and `font-weight-semibold` name them.

Each type style is four tokens, `--cds-<style>-font-size`, `-line-height`, `-font-weight` and `-letter-spacing`, and
a rule takes the ones it needs from one style:

| Style | Size | For |
| --- | --- | --- |
| `body-01` | 14px, loose | Body text: the default for the whole screen. |
| `body-compact-01` | 14px, tight | Text in a single-line control, a table cell, an empty state's line. |
| `label-01` | 12px | Labels: a status indicator, a tag, a tile's label, a card's facts, the activity feed, small notes. |
| `helper-text-01` | 12px | Explanations under or beside a value. |
| `code-01`, `code-02` | 12px, 14px | Mono text, small and body size; `code-01` for a table's numbers and times. |
| `heading-compact-01` | 14px semibold | Region titles, board column headings, a card's title, a table's headers, section headings. |
| `heading-compact-02` | 16px semibold | A page's or a dialog's title; a tile's value. |

### Sizes

`size-small` (32px), `size-medium` (40px) and `size-large` (48px) are the heights of controls: buttons, fields and
selects. `header-height` (48px) is the header's. A control picks one size for its kind and keeps it everywhere.

Grid tracks, position offsets and height caps take the scale too: a fixed row or column is a spacing or size token, an
offset is a token or a percentage (a line centred in its row sits at `top: 50%` with a translate), and a box that
scrolls past a height is capped in rem on the 8px grid (the progress list's 14rem, the run record's 22.5rem, an error
text's 4.5rem). The structure check holds every pixel value in them, every height or height cap in `em`, `vh` or `vw`
(the modal's 88% and the narrow-window page height are inherited), and every pixel value a Desk script writes: a size
`desk.js` builds, such as the factory view's minimum row, is a token in the CSS it writes, with the number it stands
for kept beside it in `view.js` (`BOX_MIN`). So a raw size there needs no one's eye. Borders, outlines and the
inherited pixel sizes above stay as they are.

## Rules

1. **Tokens only.** Every colour, font size, line height, weight, padding, margin and gap in `desk.css` is a token from
   `tokens.css`. No raw value, no new token of Paja's own; the nearest token when none is exact.
2. **The 8px grid.** Sizes and spaces come from the spacing scale, so everything lines up on multiples of 8px, with
   2px and 4px steps only inside small things.
3. **One interface font.** IBM Plex Sans for everything; IBM Plex Mono only for code-like text (see Type). Never a
   third family, never mono for prose.
4. **Colour means state or action, never decoration.** A colour other than the neutrals (background, layers, text,
   borders) says either a state (the support colours: error, success, warning, info) or that something can be acted on
   (the interactive colour, links, the primary button, the focus outline). Regions, headings and labels are
   neutral. The item tags are the one exception, as data. A state is never shown by colour alone: it is a status
   indicator, with its icon and its word (see Status).
5. **Sentence case.** Every label, title, button and heading capitalises only its first word and proper names
   (Paja's part names are proper names). No all-capitals text, no `text-transform: uppercase`. Text already on
   `main` that isn't is put right by the change that next edits it. A status indicator's word and a tag's text are
   values, not titles, and stay lower case (`needs you`, `high risk`).
6. **One primary action per view.** At most one primary button is offered in a page, and one in a dialog, at a time;
   every other action is secondary, ghost or danger (see Buttons). The header's run button is the shell's own, the
   same on every page, and is not counted with the page's.
7. **Styling lives in the stylesheets.** No `style` attribute, no `<style>` element and no write to an element's
   `.style`. A state is a class that `desk.css` styles. The one value Desk computes at run time, the factory view's row
   heights after the person drags a handle, is one rule `desk.js` adds to `desk.css`'s own sheet.
8. **Each kind of control has one region.** A control goes in the region this file gives its kind (below).
9. **This file changes with Desk.** A change to how Desk looks or is laid out updates this file in the same pull
   request.

## Where things go

Desk's window is Carbon's UI shell: four regions, each with one job. A new control goes in the region whose job it
serves, and nowhere else.

- **Header** (`#bar`), one row of `header-height` across the top that never wraps (at 1024px wide and up it fits;
  narrower, the repository switcher shrinks first). Left to right, and nothing else:
  1. the product name, "Paja - Software Factory" (the window title is "Paja");
  2. the repository switcher (`#repo-pick`, a select), shown with one repository too, so the person always sees where
     they are; with two or more it also offers `all repositories`;
  3. the factory's state: its status indicator (`running`, `paused`, `stopping` or `stopped`, see Status; `view.js`'s
     `barState`), how long a running factory has run (`for 3h 12m ·`, from the factory's `started_ms`, ticking each second)
     and the workers on an item of all it has (`1/4 working`);
  4. on the right, the actions on the whole factory: New work, then the factory's run buttons (`barButtons`: Stop now,
     then the primary, last).

  Figures, notices and errors never go in the header.
- **Navigation** (`#nav`), Carbon's side navigation on the left, under the header: one entry per page, each an icon and
  a label. The top group is the views of the work: Board, Factory, Runs, Events, Huolto. The bottom group is
  configuration: Repositories, Settings. The open entry is marked as the side navigation marks it and carries
  `aria-current="page"`. An entry for a view of one repository (its factory's views, and Huolto) is disabled, saying why
  in its tooltip, while all repositories are shown. Under Carbon's large breakpoint (1056px) the navigation folds to its icons, the label then
  only in the entry's tooltip and its accessible name. The keys stay: `b`, `f`, `e` and `s` open Board, Factory, Events
  and Settings, `n` New work and `y` the first item that needs the person.
- **Page** (`#page`), the rest of the width: what the open entry shows, top to bottom:
  1. the inline notifications (`#notifications`) that apply to the whole factory, on every page, stacked in this order
     and pushing the page down, never laid over it: the core's error (error), the items that need the person
     (warning, naming the first item and its question in one line, how many with more than one, and an Open button
     that opens that item; then each open issue outside the queue that holds work until the person closes it, the
     board's `waits_on_you`, once, as `#16 Register the CI runner waits on you: close it when it's done to start
     #12, #14 (<link>).`, and with no escalated item Open opens the first item it holds), a version mismatch (warning), a usage pause (info, with Check usage now) and a pending
     stop of Desk's run (info, `view.js`'s `stopLine`: what stopping after this step, or now, does). Which ones
     show is `view.js`'s `notifications` and `needsNotice`;
  2. the page title (`#page-title`);
  3. on Board and Factory only, the figure tiles (`#tiles`), from `view.js`'s `figureTiles`: Needs you, Running,
     Ready, Landed today and Spend today with yesterday's under it. Needs you is a figure like the others; what asks
     for the person is the warning notification, never a figure that changes colour;
  4. the page's content: the views in regions that each scroll inside themselves (the board in its columns); the factory
     view's three regions (stations, workers, next) fill the page, with a handle between each two that the person drags
     to resize them, and Kaava, which the person reads seldom, sits under them, below the fold, where the view scrolls
     to it; Repositories and Settings as one form that scrolls, Settings' Save held in view at its bottom with the
     inline error a save met above it. Repositories lists the repositories as a row list, one row each: its name and
     its status indicator (`view.js`'s `repoState`: running, stopping, failed while its last Check fails, else
     stopped), with the row's actions on the right (Remove, danger and last, while no run goes there: it asks once,
     then takes the repository off the list and the board, as `paja repo remove` does); under them its checkout
     folder in mono `code-01` `text-helper`, and what the status means in a few words when it says more than the word (when the run started, the item a run from a
     terminal works on, a failing or passing Check). What is only read when wanted is folded (`<details>`), closed
     unless said: Check details, the last Check's line per check, open when it failed; Show log, the end of the run's
     output. A raw log is never shown open in the list. Above the repositories, each project New project made that isn't
     one of them yet (`projects_unconnected`, `paja project unconnected`) is a row of its own: its name with a neutral
     tag and one ghost button (`view.js`'s `unconnectedProject`): Not on GitHub with Connect to GitHub, which puts its
     folder in Add a repository's field and moves to the GitHub repository's, or, connected but not added, Not added
     with Add to Repositories, which puts the folder there and moves to Add; under them its folder and a line on what
     to do. Then Add a repository (the checkout folder's
     field, the optional GitHub repository's field, which connects a local project to the repository the person created
     before it is added, then New project, which opens the New project modal, and Add).
     Huolto is one page that scrolls, the picked repository's record of its codebase (`paja huolto status`), read
     when the page opens, after Run now or a Close, and every 30 seconds while it is open. Top to bottom: a line on
     what Huolto is; Axes, each axis of `.paja/huolto` on the default branch (then any other the log has a record of)
     as a selectable tile in a row that wraps (`view.js`'s `huoltoAxes`): its slug in mono as the title, when it last
     ran and its latest measure, its trend, and its counts (open, regressed as the regressed tag, proposed: cited by a
     `Huolto:` issue the person hasn't answered); the first is picked until the person picks another
     (`pickedAxis`); Run now's error, an inline error notification; Run now, the page's one primary, which runs the
     picked axis (`paja huolto --axis`) and says `Running <axis>…` until it ends; then the region Open problems along
     the picked axis, with their count: a data table of them (`problemRows`), regressed first: the locus in mono, the
     kind (after the regressed tag on a regressed one), the summary with its id (in mono) and rule (in sans) under it, since when (how long
     ago it was found, the time in its tooltip), what introduced it (`Introduced by`: the commit
     that brought its locus in, in mono, then the item tag of the Paja run that landed it, if one did; `-` when
     unknown), the `Huolto:` issue citing it as a link, and at the row's end Close, a ghost button that
     opens the close modal. With none open, its empty line says whether the axis hasn't run yet (`problemsEmpty`).
- **Side panel** (`#side`), on the right: spend, workers and the activity feed, the same on every page. A feed line
  is an item's status change (`<before> →` and its new state), or a problem an agent reported: `reported`, the
  `problem` status indicator and the report's first line, the whole report in its tooltip (`view.js`'s `feedLine`). A
  report from an agent outside an item's run has no item tag and names its agent (`the triage agent reported`). A
  feed line is two rows in `label-01`: a header row with the time, the item tag (or the agent), the lead, the status
  indicator and, with every repository shown, the repository, which wraps rather than overflows; and under it, only
  when there is one, the report's first line at the line's full width, wrapping at words and breaking a long word only
  when it must. A status change takes one row; lines are `spacing-02` apart, and the feed never scrolls sideways. Its button
  (`»`, `«`) folds it to that button alone and opens it again; Desk remembers the choice across restarts (it is how
  the window looks, not Paja's state). Under Carbon's large breakpoint the side panel moves under the page, which keeps
  the window's height, and the two scroll together: nothing overlaps and nothing is cut.

Desk reads the core again every two seconds and draws the open page, the side panel and an open card's detail again
from it. A redraw keeps what the person did to the old drawing: each region, column, station and the run record stay
where they were scrolled, a folded group (`<details>`: a column's done or closed cards, a question's raw text) stays
open or closed as the person left it, and the control that had the focus has it again. A region in which the person
has text selected, or a card's detail whose field has the focus, is left alone until they are done, so a selection or
what they type is never taken away; opening another page or picking another repository lets go of the selection.

Modals open over everything, centred, and only for a task that comes back to the page: a card's detail, New work,
New project, a danger confirmation, closing Desk, closing a Huolto problem (see Modal). Toasts, what finished, stack in the top right under the header, over
the page and over an open modal (see Notifications).

## Components

Each component is built from the tokens as written here. Its colours are the roles above.

- **Button.** One of the four kinds under Buttons, below.
- **Header** (`#bar`). `background` with a `border-subtle-01` line under it, `header-height` high; the product name in
  `heading-compact-01`, the state in `label-01`, the numbers in mono.
- **Side navigation entry** (`nav-item`). A ghost button the navigation's width, `size-small` high: a 16px icon
  (`currentColor`, drawn in `index.html`) and its label, `spacing-04` apart, in `text-secondary` (`text-primary` under
  the pointer). The open one has `background-selected`, `text-primary` and a 3px `border-interactive` edge on its left.
  Disabled: `text-disabled`. Expanded 256px wide; folded, `size-large` wide with the icon centred.
- **Tabs** (`tabs`, each a `ghost tab` button). Carbon's line tabs: a row of tabs over a `border-subtle-01` rule,
  each `size-medium` high in `text-secondary` (`text-primary` under the pointer); the open one (`active`) in
  `text-primary`, semibold, with a 2px `border-interactive` edge under it. `role="tablist"`, each tab `role="tab"`
  with `aria-selected`, the panel `role="tabpanel"`. One tab stop, the open tab: Left and Right move to the tab
  beside it and open it, Home and End the first and last.
- **Progress indicator** (`progress`). Carbon's progress indicator for a modal of steps: each step (`progress-step`)
  a 2px rule with its round icon and label under it, in a row. The current step (`current`, with
  `aria-current="step"`) has a filled `interactive` icon and its label in semibold; a step done (`complete`) an
  `interactive` icon with `✓`; a step ahead a `text-secondary` ring. The rule of current and done steps is
  `interactive`, the rest `border-subtle-01`.
- **Tile** (`tile`). Carbon's tile: a `layer-01` surface with `spacing-04` by `spacing-05` inside and no edge; its
  label in `label-01` `text-secondary`, its value in mono `heading-compact-02` size, semibold, and a note under it in
  `helper-text-01` `text-helper`. Tiles sit `spacing-03` apart in a row that wraps.
- **Selectable tile** (`tile-select`, in a `fieldset.tile-group`). Carbon's radio tile: one choice of a group, each a
  `label` holding its radio button and its body (`tile-body`): a title in `heading-compact-01` (`tile-title`, with a
  tag beside it where the choice has a kind) and notes under it in `helper-text-01` `text-helper` (`tile-note`). A
  `layer-02` surface in a modal, `spacing-04` by `spacing-05` inside, with a 1px transparent edge; `layer-hover-02`
  under the pointer; the picked one (`selected`) has a `border-interactive` edge. The tiles stack `spacing-03` apart
  under the group's `legend` (`field-label`); the arrow keys move between them, as between radio buttons. New
  project's questions are these: each a group whose legend is the question and whose helper text (`field-helper`)
  its body, one tile per option, Mestari's recommended one picked from the start with the tag `Recommended` beside its
  title, then Your own answer, whose field follows the group and picks that tile as the person types. On a page they are `layer-01` (`layer-hover-01` under the pointer) and sit in a row that
  wraps, `spacing-03` apart, each 14rem to 20rem wide: Huolto's axes.
- **Trend** (`trend`). Carbon's sparkline, as bars: a measure over its last runs, oldest first, one bar
  (`trend-bar`) per run, `spacing-02` wide and `spacing-01` apart, `spacing-06` high at most, in the neutral
  `border-strong-01`. A bar's height is one of five steps (`trend-1` to `trend-5`, `spacing-02` to `spacing-06`) in
  proportion to the largest measure shown; a zero is `trend-0` (`spacing-01`); a run with no measure is a
  `spacing-01` mark in `layer-02` (`trend-none`). `view.js`'s `trend` picks the steps. It is data, not a state, so it
  has no support colour. Its text alternative (`role="img"`, `aria-label`, and its tooltip) lists the measures in
  order; each bar's tooltip names its measure and commit.
- **Inline loading** (`inline-loading`). Carbon's inline loading: while a slow call runs, the button that started it
  gives its place to a spinner and what runs ("Sending…", in `text-primary`), `spacing-03` apart, so the person sees it
  where they pressed. The spinner (`inline-loading-spinner`) is a `spacing-05` ring in `border-subtle-01` whose arc in
  `interactive` turns once every 690ms (slower when the person asks for less motion); it also opens a working
  notification, before its title. New project uses both.
- **Progress list** (`progress-list`). The progress lines a long call sends as it goes (New project's rounds, plan and
  making the project), in
  an `ol` that is a polite live region: mono `code-01`, one line each with a `border-subtle-00` divider and
  `spacing-02` above and below, newest last; the newest in `text-primary`, the ones before it in `text-secondary`. It
  scrolls inside itself past 14rem and is hidden while empty.
- **Inline notification** (`notification`). Carbon's inline notification: a `layer-01` row (`layer-02` inside a
  modal) at least `size-large` high, with a 3px edge on its left in the support colour of its kind
  (`notification-error`, `-warning`, `-info`, `-success`), its title in semibold, its text in `text-primary` on one
  line (cut with an ellipsis, the whole text in its tooltip; the error's wraps to about three lines, then scrolls)
  and at its end at most one ghost button: its action, or for an error the person may dismiss an icon button `×`.
  In a modal's body a warning's or info's text wraps instead, read whole before the person decides (New project's
  warning that Mestari stopped), and the notification keeps `spacing-05` under it.
  Notifications stack `spacing-03` apart. Which kind goes where is under Notifications, below.
- **Toast** (`toast notification`). Carbon's toast notification; see Notifications, below.
- **Form field** (`field`). Carbon's field anatomy; see Form field, below.
- **Modal** (`dialog.modal`). Carbon's modal; see Modal, below.
- **Region** (`region`). A titled part of the page or side panel, with no frame: its title (`region-title`,
  `heading-compact-01`, `text-primary`, sentence case) with a count or note beside it in `label-01` `text-secondary`
  (`region-count`), then a body that scrolls inside itself (`region-body`).
- **Board column** (`column`). A heading (`column-head`, `heading-compact-01`) with its count beside it in mono
  `text-secondary`, a 3px `border-subtle-01` rule under it, then its list of cards (`column-list`) that scrolls. No
  frame. Needs you's rule turns `support-warning`, with the needs-you icon before its title, only while it holds an
  item. Done and needs you's closed issues fold their cards under a summary line.
- **Card** (`card`). Carbon's clickable tile; see Card, below.
- **Station** (`tile station`). A tile: the part's name as its label, the count of what it holds as its value, a
  note (what the count is, what the part does), then its items, each an item tag and a line; Posti's shows the
  needs-you status indicator while it holds an item. The stations sit in one row, `spacing-01` apart, with `→`
  between them in `text-helper`. The row scrolls only sideways; a station whose items outgrow the region scrolls
  inside its own tile, never past its surface.
- **Kaava region** (`#kaava-region`). A region at the bottom of the factory view, titled Kaava with the commit every
  agent works from beside it (`region-count`, mono). Its body is a `layer-01` surface, `spacing-04` by `spacing-05`
  inside: one line in `text-primary` on why Kaava is there, then its groups side by side (`spacing-07` apart, each at
  least 24ch, wrapping): What agents are told, What a change must pass, How work comes in and goes out, each a heading
  in `label-01` `text-secondary` over a `border-subtle-01` rule, then a line per file on the default branch: its count
  in mono, what the count is in plain words, and the file's name after it in mono `label-01` `text-helper`. Which model
  each agent runs on takes the whole width under them: each role in `text-secondary` and its model in mono, in columns
  of at least 22ch; a model chosen in Settings says so. Last, in `helper-text-01` `text-helper`, for the files that
  aren't on the branch, what Paja's defaults set, then on a line of its own what there is none of (no check commands, no
  paths that wait for the person). While Kaava is read, or when it can't be, its empty state says so.
- **Row list** (a region's `li`). Rows divided by `border-subtle-00`; a dimmed one `text-helper`.
- **Data table** (`data-table`). Carbon's data table at its compact size; see Data table, below.
- **Item tag** (`tag`). The item's glyph and number in mono semibold, `text-on-color` on the item's palette colour.
  A linked tag shows a 1px `border-interactive` edge under the pointer in place of its `item-tag-edge`.
- **Tag** (`label-tag`). Carbon's read-only tag: a pill (`border-radius` 1rem) of `layer-02` with `text-primary` in
  `label-01`, `spacing-03` each side. Neutral by default; the risk and label tags have a fixed 1px edge, below.
- **Status indicator** (`status`). How every state shows; see Status, below.
- **Empty state** (`empty`). A column, table, panel or station with nothing in it says, in one line of
  `body-compact-01` in `text-secondary`, what would appear there ("Items a run is working on appear here."). Never
  blank, never a bare "Empty".
- **Meter** (`progress.meter`). A 5px bar: `layer-02` track, `support-info` fill, `support-warning` when near the
  limit, and its line under it then starts with "at the limit".
- **Stage bar** (`stages`). One 5px segment per stage, `spacing-01` apart, each in the colour of the status its state
  maps to: `support-success` done, `support-info` in progress, `support-error` failed, the `layer-02` track not
  started. Its text alternative (`role="img"`, `aria-label`, and its tooltip) names where the run is: the stage in
  progress or the one it stopped on, with its round ("review, round 2"). Each segment's tooltip names its stage and
  state.
- **Activity marks** (`activity`). A worker's last hour, one mark per five minutes: a tall `support-success` mark
  busy, a short `layer-02` one idle, so the shape says it as well as the colour. Each mark is `spacing-02` wide,
  `spacing-03` tall when busy and `spacing-01` when idle, `spacing-01` apart.
- **Badge** (`badge`). A count that needs the person: `support-warning` fill, `text-inverse` text, semibold.
- **Error text** (`error`). A section of the item's detail that couldn't be read (its run): `layer-01` surface with
  `text-error` text. A failed action is never this: it is an inline error notification (see Notifications).

## Status

One status vocabulary, used everywhere a state is shown: a card, a worker (in the factory's table and the side
panel), a run that left a worker, an event, the activity feed and the factory's state in the header. Each state has a
fixed colour from the support tokens, an icon and a word, and is never told by colour alone. The mapping is one
function, `view.js`'s `status`, which every view calls; it also reads the core's names for a state (`active`,
`queued`, `escalated`, `held`, `error`, a board column, a stage's state, a reviewer's verdict: `pass`, `block`,
`pending`). No other code maps a state to a colour or a word. The factory's workers table shows each reviewer's verdict
in its Review column as one status indicator (`passed`, `refused` or `waiting`); a worker that is merging reads
`merging · first` in its Round column's own neutral text, and the factory's shrinking note is helper text, since neither
is a state of its own. A run the Run tab finds interrupted starts its line with `stopped`. The Run tab shows each
round's verdict as a status indicator after `Round N`: `land` reads `passed` and `changes` `refused`; `escalate` and
`question` `needs you`; a round that went back to the builder for a failed check, CI, a conflict, no change, index
flags or the turn limit, and `error`, `failed`; `usage_limit` `paused`; `stopped` `stopped`. A round's reviewers'
verdicts (`land,changes`) read as one: `passed` when every one is `land`, else `needs you` for an `escalate`, else
`refused`; `view.js`'s `roundState` reads them.

| State | Word | Icon | Colour | For |
| --- | --- | --- | --- | --- |
| running | running | `◐` | `support-info` | An item a run works on; a busy worker; a factory that runs; a stage in progress. |
| waiting | waiting | `○` | `status-gray` | An item queued, or blocked by another item or its plan; an idle worker; a reviewer that hasn't answered (the core's `pending`). |
| needs you | needs you | `!` | `support-warning` | An item Paja stopped on until the person answers. |
| landed | landed | `✓` | `support-success` | An item on the default branch; a stage done. |
| failed | failed | `✕` | `support-error` | A run or worker that failed; a stage that failed; a repository whose last Check failed. |
| stopped | stopped | `■` | `status-gray` | A factory or repository that runs nothing; a worker no factory keeps; an escalated item whose issue closed. |
| paused | paused | `‖` | `support-warning` | A factory a usage window holds back. |
| stopping | stopping | `◧` | `support-warning` | A run Desk asked to stop (after this step, or now) that hasn't ended yet: the launcher's `runs.stopping`, kept across a reload. |
| passed | passed | `✓` | `support-success` | A reviewer that passed the change (the core's `pass`). |
| refused | refused | `✕` | `support-error` | A reviewer that blocked the change (the core's `block`). |
| problem | problem | `⚠` | `support-warning` | An agent reported a problem with its environment (`run.problem`): a feed line, and a mark on the card while its latest run has one. |

A state the vocabulary doesn't know shows its own word, with `?` in `status-gray`.

**Status indicator** (`status`, with `tone-info`, `tone-success`, `tone-warning`, `tone-error` or `tone-gray`). Carbon's
status indicator: the icon in the state's colour, semibold, then its word in `text-primary`, `spacing-02` apart, in
`label-01`, on one line. The icon is hidden from a screen reader, which reads the word.

## Card

A card on the board is Carbon's clickable tile (`card`): a `layer-01` surface, no edge, `spacing-04` inside, its lines
`spacing-02` apart. Under the pointer it takes `layer-hover-01`; under keyboard focus a 2px `focus` ring inside its
edge. A click anywhere but a link, or Enter while it has the focus, opens the item's detail. Its content is always in
this order:

1. **First line** (`card-head`): the item tag (the issue number, linking to the issue), the risk and label tags that
   apply, and at its end the item's status indicator, after the `problem` status indicator while an agent of its
   latest run reported a problem with its environment (`view.js`'s `cardMarks`).
2. **Title** (`card-title`): `heading-compact-01`, `text-primary`, at most three lines, cut with an ellipsis; the
   whole title in its tooltip and the detail.
3. **Facts line** (`card-facts`): `label-01`, `text-secondary`, what applies of, in order: the repository (with all
   repositories shown); the stage and round and where it runs (`review, round 2 on worker 1`); what it waits on
   (`waits on #12`, and for an issue only the person can close `waits on you: close #16 when it's done`); what
   it spent (`$0.42 · 1.2M tokens`); how long it took (a landed item). `view.js`'s `cardFacts` writes it.
4. **Stage bar**, for a running item only, with its text alternative.

## Tags

Risk and labels are tags (`label-tag`) with a fixed colour each, as a 1px edge on the neutral tag, and their text, so
the colour is never alone. `view.js`'s `labelTags` lists the ones that apply, in this order:

| Tag (class) | Text | Edge | When |
| --- | --- | --- | --- |
| High risk (`label-tag-high-risk`) | high risk | `support-error` | The card says the item is high risk (`high_risk`). |
| Follow-up (`label-tag-follow-up`) | follow-up | `status-gray` | The item has the follow-up label (its priority is `follow-up`). |
| Blocked (`label-tag-blocked`) | blocked | `support-warning` | Something holds the item back (the card's `blocked`, which the facts line names). |
| Regressed (`label-tag-regressed`) | regressed, or `<n> regressed` on an axis's tile | `support-error` | A Huolto problem still there after a change that should have fixed it landed (its `regressed`). |

The item tag (`tag`) keeps the item's own colour beside them: it is how the person follows one item across panels.

## Data table

A list whose rows have the same fields is Carbon's data table (`data-table`) at its compact size: the factory's
workers, Runs' "Left a worker" and "Landed", Events, and Huolto's open problems.

- **Headers** (`th scope="col"`): sentence case, `heading-compact-01`, `text-primary`, on `layer-02`, held in view
  while the table scrolls. A column with no visible header (a row's buttons) has one a screen reader reads. The table
  is named for a screen reader (`aria-label`).
- **Rows:** `layer-01`, a `border-subtle-00` divider, `spacing-02` above and below and `spacing-04` each side,
  `body-compact-01`, `text-secondary`; the title cell `text-primary`.
- **Numbers and times** (`cell-num`): right-aligned in mono `code-01` with tabular figures, the header too: a
  numeric column's header is right-aligned mono `code-01` in `text-primary`, not `heading-compact-01`.
- **A title's helper line** (`cell-under`): `helper-text-01` `text-helper` in sans, its code-like part (a problem's
  id, a worker's files) in mono at its start.
- **Long text** (`cell-title`): the title column takes the width left and its text is cut with an ellipsis, whole in
  its tooltip and while its row has the focus.
- **A row that opens something** (`opens`): its first cell is the link (the item tag, opening the item's detail); a
  click anywhere else on the row that isn't a link or button opens it too, and the row takes `layer-hover-01` under
  the pointer.
- **Events** are newest last, and the table stays scrolled to its end unless the person scrolled up.
- **Empty:** a table with no row is replaced by its empty state's line.
- **A form's rows** (Settings' models): the row's name is its header cell (`th scope="row"`), and each control in it
  is named for a screen reader by its row ("Model for review").

## Modal

Every modal is Carbon's modal (`dialog.modal`, opened with `showModal`): a `layer-01` surface with no frame or
rounding, `overlay` behind it, centred, at most 88% of the window high. Its parts, top to bottom:

1. **Header** (`modal-header`): the title (`modal-title`, `heading-compact-02`) that says what the modal is for, named
   to a screen reader as the modal's (`aria-labelledby`), and in the top right corner the close button
   (`modal-close`, a ghost icon button `×`, `size-large`), which does what Escape does.
2. **Body** (`modal-body`): `spacing-05` each side; the only part that scrolls, so the header and the button row stay
   in view. A failure inside the modal is an inline error notification at the body's top (`inline-errors`).
3. **Button row** (`modal-footer actions dialog-actions`): at the bottom, over a `border-subtle-01` rule, the
   buttons on the right in the order Placement sets.

Fields in a modal are `field-02`, a notification `layer-02`. Sizes: the default is 40rem wide; the item's detail is
the large modal (`modal-large`), 64rem wide and 88% of the window high.

**Focus.** Opening a modal moves the focus into it: to the control that modal names (New work's title, the danger
confirmation's and the closing question's Cancel, the item's open tab, New project's name on its first step, a Huolto close's Why), else
its first control. Tab and Shift+Tab go
round the modal's own controls and never leave it while it is open. Closing it gives the focus back to what opened it.

**Escape** closes a modal, as its close button does, unless closing would lose work, in which case it asks first.
None of Desk's modals loses work by closing: New work keeps its fields until the issue is filed, New project its
Start fields until the project is made and its interview in the event log (it reopens at the step and round recorded
there, `view.js`'s `projectStepOf`, and a round or plan Mestari is preparing goes on while it is closed), an item's
answer and talk keep their drafts, and a Huolto close keeps its Why until the problem is
closed or another's Close opens the modal. So Escape asks nothing; it does nothing only while
the modal's Cancel can't be used (New work while Claude writes the spec, the closing question while the runs stop).
The one exception is New project while it makes the project: closing would hide its progress and its error, so
Escape, the close button, Close and a click on the overlay ask once (`Close New project?`, with Close anyway as the
danger button, see Danger asks once); making it goes on either way, and what it ends with is a toast, or the
core's error above the page. A click on the overlay closes a modal too, except the closing question.
A click on the overlay is a press and a release both outside the modal: a text selection that starts
inside and is let go outside keeps the modal open.

The modals:

| Modal | Title | Body | Button row |
| --- | --- | --- | --- |
| The item's detail (`#card`, large) | The item tag and its whole title | Tabs: Question and Talk with Mestari for an item that needs the person, then Run and Run record for every item. `view.js`'s `detailTabs` lists them. | Close; on the Question tab, Send answer and requeue (primary) |
| New work (`#filing`) | New work | The progress indicator (Write, Confirm), then the step's fields or the issue as it will be filed | Write: Cancel, Write spec, Review (primary). Confirm: Cancel, Back to edit, File issue (primary) |
| New project (`#project`) | New project | The progress indicator (Start, Plan, Review plan, Create), the core's error, then while a call runs an info notification, opened by the inline loading's spinner, that says what Mestari is doing and how long it has run (`projectView`'s `working`, the time updated every second) and the progress list, then the step's part, its fields locked while a call runs. Start: the name, folder, What are you building (optional with a spec), Your spec (a `.md` file's full path) and Preferred languages fields. Plan: "Answered from your spec (N)", folded (`<details>`), each answer (`view.js`'s `specAnswers`) with the spec's line it came from and a field to put it your way; then the round's questions (`questionTiles`, see Selectable tile), or after a step that stopped a warning that Mestari stopped. Review plan: the plan as Mestari wrote it (`planSections`: what it is, Not covered (the parts of the person's spec the plan still gives no place, each noting to send the plan back, only when there are any), its first version, out of scope, each decision with who made it, you, your spec or Mestari, and why, Technologies (every technology the plan uses), then each milestone as a section of its own, `Milestone N: <title>`, its goal first, noting when it is filed (the first when the project is connected, each next one when the one before it is done), then its items numbered `<milestone>.<item>` with what each waits for), then the Note for Mestari field. On Plan and Review plan, Start another project (ghost) under them. Create: the result (`projectResult`: the folder and the skeleton it was made from, then the repository and the issues of the plan's first milestone it filed, each linked, once connected) with Connect to GitHub (the repository the person created, its field and Connect) until it is connected. `view.js`'s `projectView` says which buttons show. | Start: Cancel, Start planning (primary). Plan: Cancel, Use your recommendations for the rest, Send answers (primary; Go on after a step that stopped). Review plan: Cancel, Send back, Make project (primary). While a call runs: Close, and in the place of the button that started it the inline loading, saying it works (Starting…, Sending…, Going on…, Sending back…, Making…). Create, once it is made: Done (primary), or after a failure Cancel with Back |
| Danger confirmation (`#ask`) | The action's question ("Stop acme/app now?") | What is lost | Cancel, the danger button |
| Close a Huolto problem (`#huolto-close`) | "Close design-3?" | The problem's locus and summary, what closing records (`view.js`'s `closeAsk`), then the Why field, which must not be empty (`closeNoteError`) | Cancel, Close problem (primary) |
| Closing Desk (`#closing`) | Close Paja | The repositories still running and what stopping cuts off | Cancel, Leave them running and close, Stop them now and close (danger) |

**The Question tab** reads in the order the person decides: the question first (Mestari's brief: what the item is,
what happened, the decision; else the raw question), then the options as a radio group (`options`) with the
recommended one marked by the word `recommended` in `support-info`, an info edge and Mestari's reason under it, then
the answer field. Picking an option puts its words in the answer field, where the person can still edit them; Send
answer and requeue sends what the field holds. The talk with Mestari is its own tab: it is read before or after the
question, not beside it, and its Use this answer puts Mestari's answer in the answer field and opens the Question tab.

## Form field

Every input, text area, select and number field is Carbon's field (`field`), top to bottom:

1. **Label** (`field-label`): `label-01` in `text-secondary`, above the control, tied to it (`label for`). A radio
   group's label is its `legend`; a control in a table row is named by its row.
2. **Control**: `field-01` fill (`field-02` in a modal), no edge but a 1px `border-strong-01` line at its bottom,
   square, `size-medium` high (a text area as many lines as it needs), `spacing-05` inside each side,
   `body-compact-01`; `field-hover-01` under the pointer; a 2px `focus` outline inside its edge under focus;
   `text-placeholder` placeholder. Disabled: no bottom line, `text-disabled`. A number is a text input that takes
   digits (`inputmode="numeric"`), so a typo is refused, not read as empty. A toggle, were Desk to use one, keeps this
   anatomy; Desk has none: a choice of two words is a select.
3. **Helper text** (`field-helper`): `helper-text-01` in `text-helper` under the control, where it helps: what an
   empty field means, what the value does.
4. **Error message** (`field-error`): in place of the helper text while the value is refused, `helper-text-01` in
   `text-error`, after an icon (`!` on a `support-error` disc), saying what the field takes. The control then has
   `aria-invalid="true"` and a 2px `support-error` outline; the message is in the control's `aria-describedby` and in
   a live region, so a screen reader announces it.

**When a field is checked.** When the person leaves a field they typed in, and on submit. On submit every field is
checked, each refused one shows its message, and the first takes the focus; nothing is sent. What a field takes is
`view.js`'s: `settingErrors` (a number out of its range, or not whole), `modelErrors` (an effort with no model) and
`newWorkErrors` (no repository, no title to review, no words to write a spec from) and `projectErrors` (New project's
Start: no name or folder, neither what is built nor a spec) and `roundAnswers` (New project's Plan: Your own answer
picked but not written) and `remoteError` (Connect with no GitHub
repository); an answer, a message to Mestari, a repository's folder, New project's Note for Mestari on Send back and a Huolto close's Why (`closeNoteError`) must not be empty. New project's name, folder and spec are also checked as the person types
(`new_project_check`: the name rule `paja init --new` uses and a project folder that is free, in the core's words; a
full path for the folder, and a full path of a `.md` file for the spec), in the field. What Paja itself
refuses on submit is an inline error notification, not a field's message.

**Settings** groups its fields under a heading each (`form-heading`), as `view.js`'s `settingGroups` orders them:
Usage limits, Pace, Notifications, Running; then Models, a data table with one row per role (role, model, effort,
what the role does).

## Notifications

Desk shows a result in one of two kinds of notification, never as a paragraph near the buttons:

| What | Kind | Where | Leaves |
| --- | --- | --- | --- |
| Something that finished: an issue filed, a spec written, an answer sent, settings saved, a repository added, connected or removed, a project made, or a step of its interview done, while New project was closed, a Huolto run (`view.js`'s `huoltoRanNotice`: what it found and filed), a Huolto problem closed | Toast, `success` | Top right | On its own after 8 seconds (not while the pointer or the focus is on it), or its `×` |
| An action that changed nothing (Save with every field as it was); a run started on a repository Paja isn't set up for yet, which sets it up first | Toast, `info` | Top right | As above |
| Something that failed: a filing, a spec, an answer, a message to Mestari, a save, an add, a recommendation or a project's creation, a repository's action, closing Desk, a Huolto run or close | Inline notification, `error` | Inside the modal or page it belongs to: the body's top of its modal, over Repositories' field, over Settings' Save, in the repository's row, over Huolto's Run now (kept per repository) | When dismissed (`×`) or when the action next works |
| What applies to the whole factory: the core's error, items that need the person, a version mismatch, a usage pause, a pending stop | Inline notification | Above the page (see Where things go) | When it no longer applies |

**Toast** (`toast`): Carbon's toast notification, a `layer-02` box 24rem wide with the 3px edge of its kind on its
left, its title in semibold and its text under it in `text-primary`, wrapping; with something to open (a filed
issue), the text is the link. At its end an icon button `×`. Toasts stack `spacing-03` apart, the newest last, at
most four; they sit in a polite live region (`#toasts`), so a screen reader reads each once. A toast shown while a
modal is open is drawn in that modal's layer, over it.

An inline error is announced as it appears (`role="alert"`); one a refresh draws again (a repository's row) is not, so
it isn't read out every two seconds.

## Buttons

Carbon's button, in four kinds. Every `button` carries exactly one kind as its class; a button without one is a
blocker.

| Kind (class) | Rest | Under the pointer | Pressed | For |
| --- | --- | --- | --- | --- |
| Primary (`primary`) | `button-primary` fill, `text-on-color` | `button-primary-hover` | `button-primary-active` | The one main action of a view or dialog. |
| Secondary (`secondary`) | `button-secondary` fill, `text-on-color` | `button-secondary-hover` | `button-secondary-active` | A dialog's other real choice. |
| Ghost (`ghost`) | No fill, `link-primary` text | `background-hover`, `link-primary-hover` text | `background-active` | Low emphasis: Cancel and Close, toolbars, rows and cards. |
| Danger (`danger`) | `button-danger-primary` fill, `text-on-color` | `button-danger-hover` | `button-danger-active` | An action that ends running work, removes something or discards work. |

Every kind has the same shape: square corners, `body-compact-01` type, `spacing-05` on each side of the label, a 1px
transparent edge. **Disabled:** a filled kind takes `button-disabled` with `text-disabled`, a ghost keeps no fill with
`text-disabled`; the pointer shows it can't be used. **Focus:** under keyboard focus every button shows a 2px `focus`
ring inside its edge, with a line of `background` between the ring and the fill. **Heights:** `size-small` (the
default) in the header, the navigation, notifications and rows; `size-medium` in a dialog's or a page form's row of
actions (`dialog .actions`, `.page-actions`);
`size-large` (class `large`) is there for a button that stands alone, and Desk has none yet. **Icon-only** (class
`icon`, with its kind): square at its height, its name in `aria-label` and the same words in `title`.

### Which is which

| Kind | Buttons |
| --- | --- |
| Primary | The header's Start, or while Desk's run goes, Stop after this step. A page's or modal's confirming action: Save (Settings), Add (Repositories), Review and File issue (New work, one per step), Start planning, Send answers (Go on after a step that stopped), Make project, then Done (New project, one per step), Send answer and requeue, Run now (Huolto), Close problem (Huolto's close modal). |
| Danger | Stop now (header and Repositories), a repository's Remove, Stop them now and close, the confirming button of a danger confirmation (Close anyway, closing New project while it makes the project, Remove). |
| Secondary | Write spec, Back to edit, Use your recommendations for the rest, Send back and Back (New project), Connect (New project's Connect to GitHub, under its field), Leave them running and close, Ask Mestari. |
| Ghost | Cancel and Close, a modal's close (`×`), a toast's and an error's `×`, New work, New project (Repositories), Start another project (New project), a notification's Open and Check usage now, the item's tabs, the navigation's entries, the side panel's fold (`»`, `«`), Add a worker and a worker's remove (`−`), Use this answer, a repository's Run one item, Keep running, Stop after this step and Check, a project's Connect to GitHub and Add to Repositories (Repositories), a Huolto problem's Close. |

A repository's Remove is danger and asks once ("Remove acme/app?"), saying that nothing on GitHub or on disk changes
and that adding its folder again brings it back.

### Placement

- **One primary.** At most one primary button shows in a page, and one in a dialog, in every state; the header's is the
  shell's (rule 6). Which of the header's run buttons shows for a factory's state is `view.js`'s `barButtons`: Start
  while nothing runs; Stop after this step (primary) and Stop now (danger) while Desk's run goes; once Stop after this
  step was asked (the launcher's `runs.stopping`, so a reload keeps it), only Stop now, until the run ends.
- **Modals.** The buttons sit in the button row at the bottom (`modal-footer actions dialog-actions`), on the right:
  Cancel or Close first, then a secondary, the primary or danger button last (rightmost). The close button `×` is
  the header's, in the top right corner. A button that belongs to a part of the body (Ask Mestari under its field)
  sits under that part, as New project's Connect sits under its repository's field, and Start another project under
  the interview's Plan and Review plan.
- **Pages.** A page form's buttons sit in its own row (`actions page-actions`) under its fields: Repositories' Add
  under the folder and GitHub repository fields (Enter in either is Add), with New project before it; Settings' Save on the right of the footer that stays in view. A
  page has no Close or Cancel: the navigation leaves it.
- **Header.** The actions sit on the right after the factory's state: New work, then Stop now, then the primary last.
- **Notifications.** A notification's one button sits at its end.
- **Rows and cards.** Ghost buttons at the row's end; Stop now stays danger wherever it is.

### Labels

Verb first, sentence case, no full stop, and saying what happens ("Stop after this step", not "Stop"). A button whose
call is slow says it is working while it runs ("Stopping…", "Filing…") and can't be pressed again.

### Danger asks once

A danger action that ends running work or removes something first opens a confirmation (`#ask`): a title, a text that
names what is lost, Cancel (ghost, with the focus) and the danger button, labelled with the same verb as the button
that opened it. Close's own dialog is that confirmation for Stop them now and close: its text says what stopping cuts
off. Closing New project while it makes the project asks the same way (Close anyway): nothing is stopped, but its
progress and any error are only shown there. Nothing else asks: an action that loses nothing never confirms. A Huolto problem's Close opens its own modal for why it is closed, which is a form, not a danger confirmation.

### Keyboard

Enter in a field of a page's form presses that page's primary. Enter activates a modal's primary button (the one
showing), unless the focus is on a button, link, select, radio button or text area (a text area takes Enter as a new
line). Escape is Cancel: it closes the modal, and does nothing while Cancel can't be used. A danger confirmation has
no primary, so Enter there presses the focused button, Cancel. Every flow (file new work, answer an escalation,
change a setting, close with runs going) can be done with the keyboard alone: `n` opens New work, `y` the first item
that needs the person on its Question tab, `s` Settings; Tab reaches every control in order.

## App icon

Desk's icon, on the taskbar, the window and the installer, is an anvil and a spark: a `text-secondary` anvil with a
`support-warning` spark above it, on a `background` square with rounded corners and a `border-subtle-01` frame, so it
stays visible on a dark taskbar. It has no blue and no text, and keeps its shapes thick enough to read at 16px. The
icon is not part of the screen, so the Desk rule that colour means state or action doesn't apply to its spark.

`desk/icons/icon.svg` is the only source, drawn on a 256-unit grid with its colours copied from `tokens.css`.
`icon.png` (512px) and `icon.ico` (16, 24, 32, 48, 64 and 256px), which `tauri.conf.json` names, are made from it,
never edited by hand: run `cargo tauri icon desk/icons/icon.svg -o <an empty folder>` (or `npx @tauri-apps/cli icon`)
and copy those two files from that folder into `desk/icons/`. A change to the icon changes the SVG and both files in
the same pull request.

## Adding to Desk

1. Find the component in this file.
2. If it is here, use it as written: its tokens, its region, its states.
3. If it isn't, add it to this file in the same pull request, taken from Carbon's component of the same kind and
   written in full in Paja's words, before using it.

A one-off style is never the answer.
