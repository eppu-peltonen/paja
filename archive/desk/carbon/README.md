# Carbon Gray 100 values

`gray-100.json` holds the values of the Carbon Design System's Gray 100 (`g100`) theme that Paja Desk's tokens are
made from, read from Carbon's published npm packages. Runs that build Desk have no network access, so this file is
where a token's value is looked up; nothing in it is typed by hand. `source` names the release of each package the
values came from.

- `color`: every colour token of the theme, under Carbon's own token name (`--cds-<name>` in Carbon's CSS).
- `component`: the component colour tokens Desk may need (button, tag, notification, status), Gray 100 values only.
- `spacing`: the spacing scale, `spacing-01` (2px) to `spacing-13` (160px).
- `size`: the control heights, `size-xsmall` (24px) to `size-2xlarge` (80px).
- `header-height`: the shell header's height (48px).
- `type`: the productive type styles (label, helper text, legal, body, code, heading), each with size, line height,
  weight and letter spacing.
- `font-family`, `font-weight`: the font stacks and the weights the type styles use.

Lengths are in `rem` as Carbon publishes them, with the pixel value at Carbon's 16px base beside each.

The fonts the values name are bundled in `desk/ui/fonts/`: IBM Plex Sans (Regular, Italic, SemiBold) from
`@ibm/plex-sans` 2.0.0 and IBM Plex Mono (Regular, SemiBold) from `@ibm/plex-mono` 2.5.0, as WOFF2, with their SIL
Open Font License in `OFL.txt`. Desk loads them from its own files; nothing is fetched at run time.

To read the values again from a newer release, on a machine with network access: install `@carbon/themes` and
`@carbon/styles` with npm, then write the same keys from `@carbon/themes` (`g100`, `formatTokenName`, the
`*Tokens` groups), `@carbon/layout` (`spacing`, `sizes`) and `@carbon/type` (the type styles, `fontFamilies`,
`fontWeights`), and update `source`.
