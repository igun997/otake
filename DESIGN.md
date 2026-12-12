---
name: Otake
description: One look for the web UI (web/) and the native app (crates/otake-desktop).
colors:
  # Primitives. One hue (185, the teal of the mark) for the accent and for the neutrals.
  teal:
    50: oklch(0.975 0.012 185)
    100: oklch(0.94 0.03 185)
    200: oklch(0.885 0.055 185)
    300: oklch(0.8 0.085 185)
    400: oklch(0.715 0.1 185)
    500: oklch(0.63 0.098 185) # the mark, #3a9c92
    600: oklch(0.535 0.088 185)
    700: oklch(0.455 0.075 185)
    800: oklch(0.37 0.06 185)
    900: oklch(0.29 0.045 185)
    950: oklch(0.215 0.03 185)
  neutral:
    0: oklch(0.995 0.002 185)
    50: oklch(0.975 0.004 185)
    100: oklch(0.955 0.005 185)
    200: oklch(0.915 0.006 185)
    300: oklch(0.86 0.008 185)
    400: oklch(0.7 0.01 185)
    500: oklch(0.53 0.012 185)
    600: oklch(0.46 0.013 185)
    800: oklch(0.28 0.012 185)
    900: oklch(0.215 0.011 185)
    950: oklch(0.165 0.01 185)
  mark-ink: oklch(0.205 0.02 190) # the ink of the mark, #0c1a19
roles:
  light:
    surface-page: neutral.50
    surface-raised: neutral.0
    surface-sunken: neutral.100
    content-primary: neutral.900
    content-secondary: neutral.600
    content-tertiary: neutral.500
    border: rgb(0 0 0 / 0.08)
    border-strong: rgb(0 0 0 / 0.16)
    accent: teal.500
    on-accent: mark-ink
    accent-hover: teal.400
    accent-text: teal.700
    accent-tint: teal.50
    accent-tint-strong: teal.100
    band: teal.900
    on-band: oklch(0.97 0.012 185)
    on-band-muted: oklch(0.82 0.045 185)
    danger: oklch(0.52 0.19 27)
    warn: oklch(0.47 0.09 75)
    warn-tint: oklch(0.955 0.035 85)
  dark:
    surface-page: neutral.950
    surface-raised: neutral.900
    surface-sunken: oklch(0.135 0.009 185)
    content-primary: neutral.100
    content-secondary: oklch(0.74 0.01 185)
    content-tertiary: oklch(0.64 0.011 185)
    border: rgb(255 255 255 / 0.09)
    border-strong: rgb(255 255 255 / 0.16)
    accent: teal.500
    on-accent: mark-ink
    accent-hover: teal.400
    accent-text: oklch(0.7 0.1 185)
    accent-tint: oklch(0.26 0.04 185)
    accent-tint-strong: oklch(0.31 0.05 185)
    band: teal.900
    on-band: oklch(0.97 0.012 185)
    on-band-muted: oklch(0.82 0.045 185)
    danger: oklch(0.72 0.15 27)
    warn: oklch(0.78 0.12 80)
    warn-tint: oklch(0.3 0.05 80)
typography:
  sans: Inter (400, 500, 600)
  mono: JetBrains Mono (400)
  sizes: { caption: 12px, small: 13px, body: 15px, title: 22px, figure: 40px }
rounded: { control: 10px, card: 16px, pill: 999px }
elevation:
  raised-light: 0 0 0 1px rgb(0 0 0 / 0.05), 0 1px 2px rgb(0 0 0 / 0.04), 0 4px 10px -4px rgb(0 0 0 / 0.06)
  raised-dark: 0 0 0 1px rgb(255 255 255 / 0.09)
motion:
  ease: cubic-bezier(0.32, 0.72, 0, 1)
  press: scale 0.97, 150ms ease-out
  arrive: opacity 0 and 8px up, 220ms, 40ms apart, at most 400ms in all
  sheet: 250ms in, 180ms out
---

# Otake design

One system for both apps. The web UI writes these roles as CSS custom properties in
`web/src/styles/theme.css`; the native app as `Palette` fields in
`crates/otake-desktop/src/theme.rs`. Components use roles, never primitives, and dark mode is
the same roles with other values, never a per-component override.

The names in code are older than this file and were kept:

| Role | CSS variable | Palette field |
|---|---|---|
| surface-page | `--bg-page` | `bg_sidebar` |
| surface-raised | `--bg` | `bg` |
| surface-sunken | `--bg-sunken` | `bg_input` |
| content-primary, -secondary, -tertiary | `--text`, `--text-muted`, `--text-faint` | `text`, `text_muted`, `text_faint` |
| border, border-strong | `--border`, `--border-strong` | `border`, `border_strong` |
| accent, on-accent, accent-hover | `--accent`, `--accent-contrast`, `--accent-strong` | `accent`, `accent_contrast`, `accent_strong` |
| accent-text | `--accent-text` | `accent_text` |
| accent-tint, accent-tint-strong | `--accent-tint`, `--accent-soft` | `accent_tint`, `accent_soft` |
| band, on-band, on-band-muted | `--band`, `--on-band`, `--on-band-muted` | `band`, `on_band`, `on_band_muted` |
| danger, warn, warn-tint | `--danger`, `--warn`, `--warn-soft` | `danger`, `warn`, `warn_soft` |
| the raised elevation | `--shadow-card` | `shadow()` |

## The direction

Rooms+ — decided from `web/proto/revamp` (branch `proto-revamp`), mixed from Console and Briefing

- Base: Rooms. Files come first; the agent has a place of its own (the middle button of the bar
  on a phone, a page in the sidebar of a wide window). Soft cards on tinted paper.
- Adopted from Briefing: home. A band on the deepest teal with the day's figures in large
  numerals, then what waits for a person, the views the agent built, and what changed since
  yesterday.
- Adopted from Console: one field for the agent at the foot of the page on every screen (above
  the bar of places on a phone). It is now the dock, decided from the prototype
  `proto/agent-ux` (float, dock or panel: dock).
- Left behind from Rooms: the greeting with an "ask" card on home (the dock is that), the
  folder list on home (Files has it), the agent's button raised out of the bar (it would sit on
  the dock), the agent in the panel beside the page (the panel is the details of a file).
- Left behind from Console: flat lists without cards, mono capitals for labels, the prompt
  sign, mono text and the Run button of the command line.
- Left behind from Briefing: the conversation as the home page, the dark bar of places.
- Left behind from the reference picture: a Tasks tab (Otake has no tasks), sparkle and emoji,
  a picture behind the greeting, a microphone in the field.

## Color

- **accent** is the mark's teal and **on-accent** its ink: a primary button is ink on teal, as
  the mark is. White on this teal is 3.3:1 and is never used.
- **accent-text**: links, the open tab, a status in words. Not for paragraphs.
- **accent-tint**: behind an icon that stands for a folder or the agent; **accent-tint-strong**
  behind a short status such as "In progress".
- **band**: only the band of home and of a folder's page. Text on it is **on-band**, labels
  **on-band-muted**.
- **content-secondary** for lines under a title and for labels; **content-tertiary** only for
  placeholders and one-line metadata.
- Success is said with a check mark in ink, not with green: the accent is already a green.
- The focus ring is 2px of content-primary, 2px off the control. Never the accent.

## Surfaces

- A page is **surface-page**; what is raised off it (a card, a panel, a menu) is
  **surface-raised** with the raised elevation. One depth cue per surface: a card has the
  shadow, not also a border.
- Separators inside a card are a 1px **border**. A nested radius is the outer radius less the
  padding.
- Dark mode drops the shadow stack to one ring.

## Type

- One sans and one mono. Mono is for code, for paths and for ids. What is typed to the agent
  is in the sans.
- **figure** (40px, 600, tracking -0.03em, tabular) is only for the numbers on a band and the
  count of a card. Titles are 22px/600 with -0.01em; body is 15px/1.5.
- Headings balance their lines; paragraphs are at most 65 characters wide.
- Numbers that change or stand in a column are tabular.

## Controls

- One primary button in a view. Others are plain (surface-raised with the raised elevation)
  or text in accent-text.
- A control is at least 44px high for a finger; a mouse may get 36px. An icon button is 32px
  for a mouse (28px in the sidebar's head) and has a name.
- A text field is 16px on a touch screen, so the page does not zoom.
- The selected tab or place is told by colour and a rule, never by a heavier weight.

## Motion

- Movement is `transform` and `opacity` only, on the curve and times above; under reduced
  motion things fade in place.
- What was on the screen when it opened does not move. A result that comes in arrives in parts,
  one after the other.
- A job on a file (video, audio, image, PDF) shows one bar for the whole job and its stages
  under it: done stages get a check, the running one a spinner.
- Pressing a button scales it to 0.97. Keyboard actions and switching places do not animate.
- The agent's sheet rises 12px and fades in over 240ms when a pointer opens it, is just there
  when the keyboard does, and always leaves at once.
- A scrollbar is thin and faint until the pointer or the keyboard is in what it scrolls.

## The agent

- **The dock** is at the foot of every page but the agent's own: a pill, at most 680px wide, a
  text field that grows to five lines and a round send button. Enter sends, Shift+Enter breaks
  the line, Ctrl+J puts the cursor in it. A folder asked about is a chip in the pill.
- What the dock sends opens **the sheet**: the conversation over the page, at most 980 by 880px
  (a phone goes to the agent's screen instead). With the sheet closed, a chip above the dock
  says what the agent is doing, then that it answered, until the conversation is looked at.
- **The agent's page** (sidebar, Agent; the middle button of a phone's bar; a tab in the
  native app) is the same conversation in the page column. The thread and the composer share one column of 760px. With
  nothing asked yet the greeting, the composer and the suggestions stand in the middle.
- **The composer** of the sheet and the page is a card: the text on top, under it the folder
  as a chip and the send button. The send button is the accent only when there is something to
  send; while the agent works it holds a spinner.
- **While the agent works** a ring of colour circles the composer and the dock: one
  gradient that turns once in 2.6s, with a soft copy behind it on the web. It is the only place with more
  than the brand's hues, and it stands still under reduced motion.
- The steps of a run fold into one line ("5 steps") when it ends; a failed run stays open.
- What the agent hands back is drawn from data, with the same parts everywhere: text, figures,
  bars, a table, sources. A view can be pinned to home.
- The agent changes a workspace only through a plan: every change is a line a person can
  untick, nothing happens before Apply, and what is removed goes to the trash.
- A run that **waits for a person** says so on the warning tint, with the two answers under the
  question (Allow, Do not allow), in the thread and on its task.
- **Tasks** is a board of five columns in this order: Needs action, Running, Scheduled, Done,
  Failed. A column is a sunken panel, a task a raised card. The same tasks are one list with
  the status as a chip; a phone opens on the list. Status is never colour alone: the column or
  the chip names it.
- **Schedules** is a month from Monday, each day with at most two entries and "n more"; a
  phone shows a dot per entry. Today is the accent disc, the picked day the accent tint, and
  the picked day's entries are listed beside the month (under it when narrow). Times are 24
  hours, as the schedules themselves say them.
- A **secret** is a write-only field: once saved it shows "Saved. Leave empty to keep it." and
  never its value.

## Plugins

- A plugin brings no styling. Its views are data, drawn with the parts the agent's answers use
  (text, figures, bars, a table, sources), the fields of the settings and the app's buttons,
  so a plugin's page looks like a page of Otake in both apps and under both themes.
- A view has one of five places: a block in the plugin's part of Settings, Plugins; a card on
  home; a line in the status area of the sidebar (its first text, cut to one line); an entry in
  a file's menu that opens a dialog; a page with a row in the sidebar under Tags, with the
  puzzle icon. A phone lists the pages and the status lines on You.
- What a plugin asks for is shown before it is installed, in a prompt over the settings: how
  it runs, the hosts it reaches, whether it gets folders, what its sign-in gives. The button
  says Install or Update, never OK.
- A Word or PowerPoint file, and a file a plugin read, opens in the reading view of a note at
  the note's width, with no panel beside it.
