# Design rules

The interface is built from `web/src/lib/ui/`. Tokens live in `web/src/app.css`. Use both; do not
hand-roll a button, card, tab or label, and do not write a colour value in a component.

## Colour

- Near-black surfaces, one step apart: `--canvas`, `--bg`, `--panel`, `--raised`, `--well`. Hairlines are `--line`, control edges `--line-2`.
- Text is `--ink`, `--soft`, `--dim`. `--faint` is for timestamps, placeholders and other meta, never body text.
- Blue (`--blue`, text `--blue-text`) is the accent: the primary action, the chosen item, links, role codes.
- Sunset (`--sunset`) is light and progress: the lit slab, the progress line, a role with work in hand, NEXT. It is not a status.
- Amber and red (`--amber`, `--danger`) are for status only. Green is defined (`--ok`) and not used for status.
- Surfaces that carry text are solid. Only the mark and the scrim behind an overlay are see-through.
- Both themes come from the same tokens. Check anything new in Dark and Light.

## Type

Inter for text, JetBrains Mono for codes and commands. Body is 14/1.5. Headings use the classes
`t-h1`, `t-h2`, `t-h3`; small text `t-small`. Section labels and navigation are 11 px capitals,
spaced. Role codes (`DEV`, `PLN1`) are mono, 12 px, spaced. Operator text stays short.

## Components

| Component | Use it for |
| --- | --- |
| `Button` | Any action. `variant="primary"` is the blue pill with dark text: one per view. Default is the outlined pill, `quiet` recedes, `danger` removes or stops. `size="sm"` in rows, `lg` on a first-run screen. With `href` it is a link. |
| `Segmented` | A switch between two or three views or modes (Chat / Review, Ask / Build). |
| `Tabs`, `NavItem` | The sections of a page, and the header navigation: spaced capitals, blue underline. |
| `Card` | A raised panel that groups content. `pad` adds the standard padding. |
| `SectionLabel` | The spaced-capitals label above a group or column. |
| `RoleCode` | A role or unit code in mono. `live` when that role is working. |
| `Field` | A labelled input with its hint. |
| `ProgressLine` | Sprint and run progress: the 2 px sunset line. Never a thick bar, never blue. |
| `Mark` | The flat mark, 16 to 47 px. |
| `Mark3D` | The glass mark, 48 px and up. |
| `Wordmark`, `Lockup` | The name. NEXT is always there, in sunset. Keep one mark-layer of clear space around it. |
| `Working` | Something is thinking or busy. `variant="line"` once per chat, the default in rows. Do not use a spinner. |
| `Reveal` | The start-up animation. It plays once per browser session and is mounted in `main.ts` only. |
| `Overlay` | A picture or preview shown over the dimmed app. |

Status marks (blocked, waiting on you, done) live in `web/src/lib/ui/status/`.

## Motion

- Motion says something: work in hand, light rising, a correction. Nothing moves for decoration.
- Pills respond in 180 ms. Overlays fade in 160 ms.
- Every `Working` mark shares one clock, so a list breathes together. It pauses off screen and in a hidden tab.
- Everything has a still state under `prefers-reduced-motion`. Add one for anything new.

## Before you add something

1. Look for it in `web/src/lib/ui/index.ts`.
2. If a screen needs a variation, add a prop to the component, not a second copy in the screen.
3. New colours, radii and shadows go in `app.css` as tokens, in both themes.
