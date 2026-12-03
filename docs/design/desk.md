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
| `background-hover`, `background-active`, `background-selected` | A row or a ghost button on `background`, under the pointer, pressed, or selected. |
| `layer-01`, `layer-02`, `layer-03` | Surfaces stacked on the background: a card or station on `background` is `layer-01`; something on `layer-01` is `layer-02`. Also the empty track of a meter or a stage bar (`layer-02`). |
| `layer-hover-01`, `layer-hover-02` | A clickable row or card on that layer under the pointer. |
| `field-01`, `field-02` | An input, text area or select on `background` (`01`) or on `layer-01` (`02`); `field-hover-01` under the pointer. |
| `overlay` | Behind an open dialog. |
| `text-primary` | Body text, titles, figures. |
| `text-secondary` | Labels, column and section headings, the names beside values. |
| `text-helper` | Text that explains or annotates: times, counts, file lists, dimmed rows. |
| `text-placeholder` | A field's placeholder. |
| `text-error` | Text that reports an error. |
| `text-on-color` | Text on a filled colour: a primary button, an item tag. |
| `text-inverse` | Text on a light fill (`support-warning` behind a badge). |
| `text-disabled` | Text of a control that can't be used. |
| `border-subtle-00`, `border-subtle-01` | Dividers between rows (`00`) and the edges of boxes and fields (`01`). |
| `border-strong-01` | An edge that has to read clearly, such as a field that must be noticed. |
| `border-interactive` | The edge of the selected tab, and anything under the pointer that can be clicked or dragged. |
| `border-disabled` | The edge of a control that can't be used. |
| `link-primary`, `link-primary-hover` | A link, and the text of a ghost button. |
| `interactive` | The colour of action where no narrower token fits. |
| `focus` | The keyboard focus outline. |
| `support-error` | State: failed, blocked, refused. A failed stage. |
| `support-success` | State: done, passed, running well. |
| `support-warning` | State: needs the person, near a limit, paused. |
| `support-info` | State: in progress, or information to notice (a recommendation). |
| `status-gray` | State: stopped or idle. |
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
| `spacing-03` | 8px | Inside a card, a box body, a button; between controls in a row. |
| `spacing-04` | 12px | Between boxes and columns; the page's edges. |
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
| `body-compact-01` | 14px, tight | Text in a single-line control or a dense row. |
| `label-01` | 12px | Labels and figures in the header, the activity feed, small notes. |
| `helper-text-01` | 12px | Explanations under or beside a value. |
| `code-01`, `code-02` | 12px, 14px | Mono text, small and body size. |
| `heading-compact-01` | 14px semibold | Box titles, section headings inside a box, a station's name. |
| `heading-compact-02` | 16px semibold | A dialog's title; a large figure. |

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
   (the interactive colour, links, the primary button, the focus outline). Box frames, headings and labels are
   neutral. The item tags are the one exception, as data.
5. **Sentence case.** Every label, title, button and heading capitalises only its first word and proper names
   (Paja's part names are proper names). No all-capitals text, no `text-transform: uppercase`. Text already on
   `main` that isn't (the lower-case box titles) is put right by the change that next edits it.
6. **One primary action per view.** At most one primary button is offered in a view, and one in a dialog, at a time;
   every other action is secondary, ghost or danger (see Buttons).
7. **Styling lives in the stylesheets.** No `style` attribute, no `<style>` element and no write to an element's
   `.style`. A state is a class that `desk.css` styles. The one value Desk computes at run time, the factory view's row
   heights after the person drags a handle, is one rule `desk.js` adds to `desk.css`'s own sheet.
8. **Each kind of control has one region.** A control goes in the region this file gives its kind (below).
9. **This file changes with Desk.** A change to how Desk looks or is laid out updates this file in the same pull
   request.

## Where things go

Desk's window is four regions, top to bottom and left to right. The changes that build each region fill in its rules
here.

- **Header** (`#bar`): what the whole factory is doing now (the figures, whether it runs) and the actions on the whole
  factory (start, stop, new work). The core's errors appear laid over the screen just under it, so no region moves.
- **Navigation** (`#views`): one tab per view, the Repositories and Settings dialogs, and the repository filter on the
  right. Notices and warnings that apply to the whole screen sit under it, across the full width.
- **Page** (`#screen`'s view): the open view, in boxes that each scroll inside themselves.
- **Side panel** (`#side`): spend, workers and the activity feed, beside the page.

Dialogs open over everything, centred; notices the person dismisses stay over the bottom-left corner.

## Components

Each component is built from the tokens as written here. Its colours are the roles above.

- **Button.** One of the four kinds under Buttons, below.
- **Tab** (`view-tab`, `tab`). A `view-tab` is a ghost button in neutral text (`text-secondary`, `text-primary` under
  the pointer); the active one `text-primary` with a `border-interactive` edge. A `tab` is neutral text whose active
  one is underlined.
- **Field** (input, text area, select). `field-01` fill, `border-subtle-01` edge, `text-primary` text,
  `text-placeholder` placeholder.
- **Box** (`box`). A region of the page or side panel: a 2px `border-subtle-01` frame with its title
  (`heading-compact-01`, regular weight, `text-primary`) set into the top edge, and a body that scrolls.
- **Card and station** (`card`, `station`). `layer-01` surface with a `border-subtle-00` edge; a clickable one turns
  its edge `border-interactive` under the pointer; one that needs the person turns it `support-warning`.
- **Row list** (a box's `li`). Rows divided by `border-subtle-00`; a clickable row takes `layer-hover-01` under the
  pointer; a dimmed one `text-helper`.
- **Table** (`table.workers`). Headings `text-secondary`, semibold, sentence case; numbers right-aligned in mono.
- **Item tag** (`tag`). The item's glyph and number in mono semibold, `text-on-color` on the item's palette colour.
- **Meter** (`progress.meter`). A 5px bar: `layer-02` track, `support-info` fill, `support-warning` when near the
  limit.
- **Stage bar** (`stages`). One segment per stage: `layer-02` not started, `support-info` in progress,
  `support-success` done, `support-error` failed.
- **Status dot** (`dot`). `status-gray` stopped, `support-success` running, `support-warning` paused.
- **Badge** (`badge`). A count that needs the person: `support-warning` fill, `text-inverse` text, semibold.
- **Error** (`error`, `warning`, the notices). `layer-01` surface with `text-error` text.
- **Notice** (`notice`). A state the person should know that isn't an error: `support-warning` text over a
  `support-warning` rule.
- **Dialog.** `background` surface, 2px `border-subtle-01` frame, `spacing-05` inside, `overlay` behind it.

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
default) in the header, the navigation and rows; `size-medium` in a dialog's row of actions (`dialog .actions`);
`size-large` (class `large`) is there for a button that stands alone, and Desk has none yet. **Icon-only** (class
`icon`, with its kind): square at its height, its name in `aria-label` and the same words in `title`.

### Which is which

| Kind | Buttons |
| --- | --- |
| Primary | The header's Start, or while Desk's run goes, Stop after this step. A dialog's confirming action: Save, File issue, Add, Send answer. |
| Danger | Stop now (header and Repositories), Stop them now and close, the confirming button of a danger confirmation. |
| Secondary | Write spec, Review, Edit, Leave them running and close, Ask Mestari. |
| Ghost | Cancel and Close, New work, Check usage now, Dismiss, the view tabs, Add a worker and a worker's remove (`−`), a card's Choose and Use this answer, a repository's Run one item, Keep running, Stop after this step and Check. |

Desk has no action that removes a repository; one added later is danger and asks once.

### Placement

- **One primary.** At most one primary button shows in a view, and one in a dialog, in every state. Which of the
  header's run buttons shows for a pool's state is `view.js`'s `barButtons`: Start while nothing runs; Stop after this
  step (primary) and Stop now (danger) while Desk's run goes; once Stop after this step was asked, only Stop now.
- **Dialogs.** The buttons sit in one row at the bottom (`actions dialog-actions`), on the right: Cancel or Close
  first, the primary or danger button last (rightmost). Repositories' row is its path field, then Add. A card's detail
  is a panel to read, not a choice: its Close sits on its title line, and its answer's Send answer under the answer box.
- **Header.** The actions sit on the right after the pool's state: New work, then Stop now, then the primary last.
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

Enter activates a dialog's primary button (the one showing), unless the focus is on a button, link, select or text
area (a text area takes Enter as a new line). Escape is Cancel: it closes the dialog, and does nothing while Cancel
can't be used. A danger confirmation has no primary, so Enter there presses the focused button, Cancel.

## Adding to Desk

1. Find the component in this file.
2. If it is here, use it as written: its tokens, its region, its states.
3. If it isn't, add it to this file in the same pull request, taken from Carbon's component of the same kind and
   written in full in Paja's words, before using it.

A one-off style is never the answer.
