# DESIGN.md

The visual system for **scale me up**. It is a working studio, not a dashboard:
quiet charcoal, editorial type, technical data, and one acid-lime accent. The
image is the subject; the UI is the frame around it.

## Principles

1. **Image first.** The canvas gets the space. Chrome stays thin, dark and calm.
2. **One accent.** Lime marks the active choice, progress and the primary action.
   Orange is reserved for interruption, error and skipped work.
3. **Editorial, not decorative.** Serif titles and generous negative space sit
   beside mono labels and exact values. Avoid cards inside cards, gradients and
   ornamental illustrations.
4. **Explain in place.** A small `i` button opens one shared tooltip; `?` opens
   the field guide. Do not hide essential behavior in a modal-only tour.
5. **Honest states.** Disabled controls look disabled. Unavailable engines say so.
   A skipped job says skipped, not done.

## Layout

```text
topbar: brand · project name / dimensions · actions
┌────────────────────────────────────────┬──────────────┐
│ canvas / stage tools                   │ Inspector    │
│                                        │ settings     │
├────────────────────────────────────────┤              │
│ queue bar (only while work is active)  │              │
│ Runs filmstrip · Queue button          │              │
└────────────────────────────────────────┴──────────────┘
```

- Desktop: fluid stage plus a fixed right rail of `326px`.
- The filmstrip at the bottom of the stage is the visual run history; its header
  carries the run count and the Queue button.
- The drawn region is a preview tool, not a layer or a final crop. The inspector
  always edits the global scale, creativity, engine and tile settings.
- Below `820px` the settings rail becomes an off-canvas panel with a scrim; the
  stage keeps its full width. Below `560px`, trim labels and stack dialog controls.
- Dialogs are native `<dialog>` elements in the top layer. Keep the shared hint
  tooltip movable into an open dialog so it is never hidden by the backdrop.

## Tokens

| Token | Value | Use |
|---|---|---|
| `--bg` | `#0c0e0b` | page / stage background |
| `--bg-soft` | `#10130f` | soft wells and fields |
| `--panel` | `#121510` | rails and filmstrip |
| `--panel-2` | `#181c16` | raised rows, queue items |
| `--panel-3` | `#1e231c` | hover / pressed surfaces |
| `--line` | `rgba(233,229,216,.09)` | hairlines |
| `--line-strong` | `rgba(233,229,216,.18)` | focus and active borders |
| `--text` | `#e9e5d8` | primary text |
| `--text-soft` | `#c7c3b5` | secondary copy |
| `--muted` | `#8d9385` | labels and metadata |
| `--faint` | `#62685c` | tertiary hints |
| `--accent` | `#d8ff63` | active state, progress, primary |
| `--accent-ink` | `#151a08` | text on lime |
| `--orange` | `#ff7a45` | warning / skipped / interrupted |
| `--danger` | `#ff6b5e` | destructive actions and failures |

Type: **Iowan Old Style / Palatino** for editorial headings, **Avenir Next** for
UI copy, **SF Mono** for numbers, hashes, shortcuts and status labels. Body text
is 13px. Metadata is 9–10px with slight tracking. Do not introduce a fourth
typeface.

Radii are modest: `--radius: 8px` for dialogs and larger surfaces, 3–5px for
buttons and rows. Avoid pill shapes except tiny state badges.

## Components

- **Buttons** — `.btn.primary` is lime with dark ink; `.btn.ghost` is a hairline
  outline. `.mini-btn` is the compact utility size used for Queue, Reset and Skip.
  Every button needs an accessible label and a real disabled state.
- **Chips and segmented controls** — selected state is lime text/background, never
  only a shadow. The creativity chips and scale segments use the same language.
- **Inputs** — dark well, hairline border, lime focus ring. Labels are uppercase
  mono; values are readable at a glance. The JPEG quality control shows its value
  live and is disabled for PNG.
- **Queue rows** — one row per job: kind, label, status, dimensions, stage, a 3px
  progress track and a Skip action only while that job is still queued. Running
  work is never presented as cancellable. Finished rows stay visible briefly so
  the queue has a readable end state.
- **Run cards** — image thumb, `preview`/`render` tag, optional `cache` tag, label.
  Clicking opens the comparison dialog. Never use a run card as a destructive
  target.
- **Dialogs** — `result-dialog` is also the base for Studio settings and Queue.
  Head, scrollable body, footer. The close control is an icon button at top right.
- **Tooltip** — one singleton, positioned near the `i` button, dismissed on scroll,
  Escape or outside click. Text is one or two specific sentences, not marketing.

## Motion

Motion is functional: 120–220ms ease-out for tooltips, queue bars and panel
reveals. The progress sheen is the only looping decoration. Respect
`prefers-reduced-motion: reduce`; disable reveal animations and the sheen, keep
state changes instant.

## Copy

- English UI, sentence case for controls, title case only for proper names.
- Verbs are direct: **Render**, **Preview region**, **Skip**, **Save settings**.
- Be exact about limits: a region is a preview aid, not a final crop; Render covers
  the whole image; the published 46s/3.5min/91s timings are H100-class, not a Mac
  promise.
- Avoid “AI magic”, “enhance”, “upscale everything” and fake model choices. One
  neural model is wired in: Kandinsky ImageSR 2.0, plus Lanczos fallback.

## Accessibility

- Keep focus-visible lime outlines; do not remove them.
- Icon-only buttons need `aria-label` and a `title`.
- Dialogs must be reachable by keyboard and close on Escape.
- Status is never color-only: queue rows spell out `rendering`, `waiting`,
  `skipped`, `done` or `error`.

## Source map

- `web/index.html` — structure and copy.
- `web/styles.css` — tokens, layout, components, responsive rules.
- `web/app.js` — state, canvas, queue rendering and API calls.
- `AGENTS.md` — engineering rules. This file is the visual companion.
