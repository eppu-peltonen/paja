# Paja Desk's design system

Part of Kaava. [`canon.md`](./canon.md) says how code is shaped; this file says how Paja Desk looks and where its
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
and `desk/ui/*.js`, no `style` attribute and no write to an element's `.style`.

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
| `border-strong-01` | An edge that has to read clearly, such as a field that must be noticed. |
| `border-interactive` | The edge of the open navigation entry, and anything under the pointer that can be clicked or dragged. |
| `border-disabled` | The edge of a control that can't be used. |
| `link-primary`, `link-primary-hover` | A link, and the text of a ghost button. |
| `interactive` | The colour of action where no narrower token fits. |
| `focus` | The keyboard focus outline. |
| `support-error` | State: failed, refused. A failed stage. The high-risk tag's edge. |
| `support-success` | State: landed, passed. A done stage. |
| `support-warning` | State: needs you, paused, near a limit. The blocked tag's edge. |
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
lists, item numbers in tags, and numbers in figures and tables (with tabular figures). Weights are regular (400) and
semibold (600); `font-weight-regular` and `font-weight-semibold` name them.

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
  1. the product name, Paja Desk;
  2. the repository switcher (`#repo-pick`, a select), shown with one repository too, so the person always sees where
     they are; with two or more it also offers `all repositories`;
  3. the pool's state: its status indicator (`running`, `paused` or `stopped`, see Status) and the workers up of all
     it has;
  4. on the right, the actions on the whole factory: New work, then the pool's run buttons (`barButtons`: Stop now,
     then the primary, last).

  Figures, notices and errors never go in the header.
- **Navigation** (`#nav`), Carbon's side navigation on the left, under the header: one entry per page, each an icon and
  a label. The top group is the views of the work: Board, Factory, Runs, Events. The bottom group is configuration:
  Repositories, Settings. The open entry is marked as the side navigation marks it and carries
  `aria-current="page"`. An entry for a view of one repository's pool is disabled, saying why in its tooltip, while all
  repositories are shown. Under Carbon's large breakpoint (1056px) the navigation folds to its icons, the label then
  only in the entry's tooltip and its accessible name. The keys stay: `b`, `f`, `e` and `s` open Board, Factory, Events
  and Settings, `n` New work and `y` the first item that needs the person.
- **Page** (`#page`), the rest of the width: what the open entry shows, top to bottom:
  1. the inline notifications (`#notifications`) that apply to the whole factory, on every page, stacked in this order
     and pushing the page down, never laid over it: the core's error (error), the items that need the person
     (warning, naming the first item and its question in one line, how many with more than one, and an Open button
     that opens that item), a version mismatch (warning) and a usage pause (info, with Check usage now). Which ones
     show is `view.js`'s `notifications` and `needsNotice`;
  2. the page title (`#page-title`);
  3. on Board and Factory only, the figure tiles (`#tiles`), from `view.js`'s `figureTiles`: Needs you, Running,
     Ready, Landed today and Spend today with yesterday's under it. Needs you is a figure like the others; what asks
     for the person is the warning notification, never a figure that changes colour;
  4. the page's content: the views in regions that each scroll inside themselves (the board in its columns); the
     factory view's three regions (stations, workers, next) with a handle between each two that the person drags to
     resize them; Repositories and Settings as one form that scrolls, Settings' Save held in view at its bottom.
- **Side panel** (`#side`), on the right: spend, workers and the activity feed, the same on every page. Its button
  (`»`, `«`) folds it to that button alone and opens it again; Desk remembers the choice across restarts (it is how
  the window looks, not Paja's state). Under Carbon's large breakpoint the side panel moves under the page, which keeps
  the window's height, and the two scroll together: nothing overlaps and nothing is cut.

Dialogs open over everything, centred, and only for a task that comes back to the page: a card's detail, New work, a
danger confirmation, closing Desk. Notices the person dismisses (a filed issue, a failed answer) stay over the
bottom-left corner.

## Components

Each component is built from the tokens as written here. Its colours are the roles above.

- **Button.** One of the four kinds under Buttons, below.
- **Header** (`#bar`). `background` with a `border-subtle-01` line under it, `header-height` high; the product name in
  `heading-compact-01`, the state in `label-01`, the numbers in mono.
- **Side navigation entry** (`nav-item`). A ghost button the navigation's width, `size-small` high: a 16px icon
  (`currentColor`, drawn in `index.html`) and its label, `spacing-04` apart, in `text-secondary` (`text-primary` under
  the pointer). The open one has `background-selected`, `text-primary` and a 3px `border-interactive` edge on its left.
  Disabled: `text-disabled`. Expanded 256px wide; folded, `size-large` wide with the icon centred.
- **Tab** (`tab`). Neutral text whose active one is underlined.
- **Tile** (`tile`). Carbon's tile: a `layer-01` surface with `spacing-04` by `spacing-05` inside and no edge; its
  label in `label-01` `text-secondary`, its value in mono `heading-compact-02` size, semibold, and a note under it in
  `helper-text-01` `text-helper`. Tiles sit `spacing-03` apart in a row that wraps.
- **Inline notification** (`notification`). Carbon's inline notification: a `layer-01` row at least `size-large` high,
  with a 3px edge on its left in the support colour of its kind (`notification-error`, `-warning`, `-info`), its
  title in semibold, its text in `text-primary` on one line (cut with an ellipsis, the whole text in its tooltip; the
  error's wraps to about three lines, then scrolls) and at its end at most one ghost button: its action, or for an
  error the person may dismiss an icon button `×`. Notifications stack `spacing-03` apart.
- **Field** (input, text area, select). `field-01` fill, `border-subtle-01` edge, `text-primary` text,
  `text-placeholder` placeholder.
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
  between them in `text-helper`.
- **Kaava row** (`#kaava`). Under the stations: the label Kaava (`label-01`, `text-secondary`), then a neutral tag
  for the commit every agent works from and one for each of Kaava's files with what it holds, then the label Roles
  and a tag for each role's model.
- **Row list** (a region's `li`). Rows divided by `border-subtle-00`; a dimmed one `text-helper`.
- **Data table** (`data-table`). Carbon's data table at its compact size; see Data table, below.
- **Item tag** (`tag`). The item's glyph and number in mono semibold, `text-on-color` on the item's palette colour.
- **Tag** (`label-tag`). Carbon's read-only tag: a pill (`border-radius` 1rem) of `layer-02` with `text-primary` in
  `label-01`, `spacing-03` each side. Neutral for Kaava's parts; the risk and label tags have a fixed 1px edge, below.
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
  busy, a short `layer-02` one idle, so the shape says it as well as the colour.
- **Badge** (`badge`). A count that needs the person: `support-warning` fill, `text-inverse` text, semibold.
- **Error** (`error`, the notices). An error inside a form, a card or a repository's row: `layer-01` surface with
  `text-error` text. The core's error for the whole screen is an inline notification.
- **Dialog.** `background` surface, 2px `border-subtle-01` frame, `spacing-05` inside, `overlay` behind it.

## Status

One status vocabulary, used everywhere a state is shown: a card, a worker (in the factory's table and the side
panel), a run that left a worker, an event, the activity feed and the pool's state in the header. Each state has a
fixed colour from the support tokens, an icon and a word, and is never told by colour alone. The mapping is one
function, `view.js`'s `status`, which every view calls; it also reads the core's names for a state (`active`,
`queued`, `escalated`, `held`, `error`, a board column, a stage's state). No other code maps a state to a colour or a
word.

| State | Word | Icon | Colour | For |
| --- | --- | --- | --- | --- |
| running | running | `◐` | `support-info` | An item a run works on; a busy worker; a pool that runs; a stage in progress. |
| waiting | waiting | `○` | `status-gray` | An item queued, or blocked by another item or its plan; an idle worker. |
| needs you | needs you | `!` | `support-warning` | An item Paja stopped on until the person answers. |
| landed | landed | `✓` | `support-success` | An item on the default branch; a stage done. |
| failed | failed | `✕` | `support-error` | A run or worker that failed; a stage that failed. |
| stopped | stopped | `■` | `status-gray` | A pool that runs nothing; a worker no pool keeps; an escalated item whose issue closed. |
| paused | paused | `‖` | `support-warning` | A pool a usage window holds back. |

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
   apply, and at its end the item's status indicator.
2. **Title** (`card-title`): `heading-compact-01`, `text-primary`, at most three lines, cut with an ellipsis; the
   whole title in its tooltip and the detail.
3. **Facts line** (`card-facts`): `label-01`, `text-secondary`, what applies of, in order: the repository (with all
   repositories shown); the stage and round and where it runs (`review, round 2 on worker 1`); what it waits on; what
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

The item tag (`tag`) keeps the item's own colour beside them: it is how the person follows one item across panels.

## Data table

A list whose rows have the same fields is Carbon's data table (`data-table`) at its compact size: the factory's
workers, Runs' "Left a worker" and "Landed", and Events.

- **Headers** (`th scope="col"`): sentence case, `heading-compact-01`, `text-primary`, on `layer-02`, held in view
  while the table scrolls. A column with no visible header (a row's buttons) has one a screen reader reads. The table
  is named for a screen reader (`aria-label`).
- **Rows:** `layer-01`, a `border-subtle-00` divider, `spacing-02` above and below and `spacing-04` each side,
  `body-compact-01`, `text-secondary`; the title cell `text-primary`.
- **Numbers and times** (`cell-num`): right-aligned in mono `code-01` with tabular figures, the header too.
- **Long text** (`cell-title`): the title column takes the width left and its text is cut with an ellipsis, whole in
  its tooltip and while its row has the focus.
- **A row that opens something** (`opens`): its first cell is the link (the item tag, opening the item's detail); a
  click anywhere else on the row that isn't a link or button opens it too, and the row takes `layer-hover-01` under
  the pointer.
- **Events** are newest last, and the table stays scrolled to its end unless the person scrolled up.
- **Empty:** a table with no row is replaced by its empty state's line.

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
| Primary | The header's Start, or while Desk's run goes, Stop after this step. A page's or dialog's confirming action: Save (Settings), Add (Repositories), File issue, Send answer. |
| Danger | Stop now (header and Repositories), Stop them now and close, the confirming button of a danger confirmation. |
| Secondary | Write spec, Review, Edit, Leave them running and close, Ask Mestari. |
| Ghost | Cancel and Close, New work, a notification's Open and Check usage now and its dismiss (`×`), Dismiss, the navigation's entries, the side panel's fold (`»`, `«`), Add a worker and a worker's remove (`−`), a card's Choose and Use this answer, a repository's Run one item, Keep running, Stop after this step and Check. |

Desk has no action that removes a repository; one added later is danger and asks once.

### Placement

- **One primary.** At most one primary button shows in a page, and one in a dialog, in every state; the header's is the
  shell's (rule 6). Which of the header's run buttons shows for a pool's state is `view.js`'s `barButtons`: Start
  while nothing runs; Stop after this step (primary) and Stop now (danger) while Desk's run goes; once Stop after this
  step was asked, only Stop now.
- **Dialogs.** The buttons sit in one row at the bottom (`actions dialog-actions`), on the right: Cancel or Close
  first, the primary or danger button last (rightmost). A card's detail is a panel to read, not a choice: its Close
  sits on its title line, and its answer's Send answer under the answer box.
- **Pages.** A page form's buttons sit in its own row (`actions page-actions`): Repositories' row is its path field,
  then Add (Enter in the field is Add); Settings' Save sits on the right of the footer that stays in view. A page has
  no Close or Cancel: the navigation leaves it.
- **Header.** The actions sit on the right after the pool's state: New work, then Stop now, then the primary last.
- **Notifications.** A notification's one button sits at its end.
- **Rows and cards.** Ghost buttons at the row's end; Stop now stays danger wherever it is.

### Labels

Verb first, sentence case, no full stop, and saying what happens ("Stop after this step", not "Stop"). A button whose
call is slow says it is working while it runs ("Stopping…", "Filing…") and can't be pressed again.

### Danger asks once

A danger action that ends running work or removes something first opens a confirmation (`#ask`): a title, a text that
names what is lost, Cancel (ghost, with the focus) and the danger button, labelled with the same verb as the button
that opened it. Close's own dialog is that confirmation for Stop them now and close: its text says what stopping cuts
off. Nothing else asks: an action that loses nothing never confirms.

### Keyboard

Enter in a field of a page's form presses that page's primary. Enter activates a dialog's primary button (the one showing), unless the focus is on a button, link, select or text
area (a text area takes Enter as a new line). Escape is Cancel: it closes the dialog, and does nothing while Cancel
can't be used. A danger confirmation has no primary, so Enter there presses the focused button, Cancel.

## Adding to Desk

1. Find the component in this file.
2. If it is here, use it as written: its tokens, its region, its states.
3. If it isn't, add it to this file in the same pull request, taken from Carbon's component of the same kind and
   written in full in Paja's words, before using it.

A one-off style is never the answer.
