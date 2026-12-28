# Design rules

The interface is built from `web/src/lib/ui/`. Tokens live in `web/src/app.css`. Use both; do not
hand-roll a button, card, tab or label, and do not write a colour value in a component.

## Colour

- Near-black surfaces, one step apart: `--canvas`, `--bg`, `--panel`, `--raised`, `--well`. Hairlines are `--line`, control edges `--line-2`.
- Text is `--ink`, `--soft`, `--dim`. `--faint` is for timestamps, placeholders and other meta, never body text. It holds 4.5:1 on every resting surface. A hovered, chosen or current row turns its `--faint` text into `--dim` by itself (the rule is in `app.css`), so do not restate it per screen.
- Blue (`--blue`, text `--blue-text`) is the accent: the primary action, the chosen item, links, role codes.
- Sunset (`--sunset`) is light and progress: the lit slab, the progress line, a role with work in hand, NEXT. It is not a status.
- Amber and red (`--amber`, `--danger`) are for status only. Green is defined (`--ok`) and not used for status. A pull request is the exception: it has its own quiet pastels (`--pr-*`), with green for ready to merge and purple for merged. Use them nowhere else.
- Surfaces that carry text are solid. Only the mark and the scrim behind an overlay are see-through.
- Both themes come from the same tokens. Check anything new in Dark and Light.

## Type

Inter for text, JetBrains Mono for codes and commands. Body is 14/1.5. Headings use the classes
`t-h1`, `t-h2`, `t-h3`; small text `t-small`. Section labels and navigation are 11 px capitals,
spaced. Role codes (`DEV`, `PLN1`) are mono, 12 px, spaced. Operator text stays short.

## Components

| Component | Use it for |
| --- | --- |
| `Button` | Any action. `variant="primary"` is the blue pill with dark text: one per view. Default is the outlined pill, `quiet` recedes, `danger` removes something for good. `size="sm"` in rows, `lg` on a first-run screen, `field` beside an input (38 px, the input's height). `round` is an icon alone and needs an `aria-label`. With `href` it is a link. |
| `Stop` | Stopping a run, a job, a check or a research run. The quiet pill with the stop square: grey at rest, ink on hover, never red. `label` when "Cancel" is not the word, `stopping` once it has been asked, `confirming` for the second press where a stop is asked twice. |
| `Segmented` | A switch between two or three views or modes (Chat / Review, Ask / Build). `fill` in a dialog or a form: full width, 32 px high. |
| `ChoiceCards` | Two to four things to begin with, side by side, two by two in a dialog or on a phone: an icon, a name and one short line each, centred. The chosen one is blue. |
| `QuickIcon` | The picture of a quick start: 44 px on its card, 30 on its dialog, 16 to 20 beside a chat's name. The mark's plates, the action in ink, one piece in sunset. Put `qi-host` on the control around it and it moves once when pointed at. A new task draws its icon in this family (`quickIcons.ts`). |
| `Tabs`, `NavItem` | The sections of a page, and the header navigation: spaced capitals, blue underline. |
| `Card` | A raised panel that groups content. `pad` adds the standard padding. `as="details"` is a card that opens. |
| `SectionLabel` | The spaced-capitals label above a section or a column. |
| `GroupLabel` | The label over one group inside a list or a column, such as one stream's records: the spaced label, the group's `count`, a hairline to the edge. One per group; the rows under it do not repeat it. A lone group that the page already names goes without. `as` is the heading level. |
| `RoleCode` | A role or unit code in mono. `live` when that role is working. |
| `Ripple` | The glow behind an agent's icon on its card: `tone` sky for working, sea for a shared seat in use, amber for queued, grey for paused or draining. `live` sends one soft wave through it every 2.6 s. First child of a positioned card, with the card's content lifted over it. |
| `Field` | A labelled input with its hint. The label is a string or a snippet; `for` when the input is not its direct child. `dense` in a packed form. |
| `Picker` | One record from a list: a conversation, a feature, a stream. The browser's select does the choosing and the closed state is drawn: `selected` cut with an ellipsis, one `meta`, the chevron. `wrap` in a form. Do not set a height on a bare `select`. |
| `PickerButton` | The picker's closed face as a button, where choosing opens a list of whole rows that a select would flatten to text: the DevOps chats on a phone. `label` says what opens. |
| `ConversationRow` | One chat in a history list: the title cut after two lines, one status in the column down the right, a `meta` line. `current` is the one in view, raised. `as="div"` for a row that opens nothing, such as the chat being drafted. |
| `ListRow` | One row of a list inside a `Card`: a machine, a project, a thing that waits. The name, its `codes` in mono, one line of `detail` (`mono` for a path), a `note` for a second name, one status at the right end. Put the rows in `<ul class="list-rows">`. With `onclick` it is a button, with `href` a link. `quiet` for one that is only listed. |
| `Slider` | A value on a scale, such as a percentage in steps of 5. `format` writes the value beside the track. |
| `Checkbox` | An on or off choice in a form, with its words. Without children it is the bare box for a row that has its own label. `bind:group` and `value` pick from a list. |
| `ProgressLine` | Sprint and run progress: the 2 px sunset line. Never a thick bar, never blue. A step that failed or is blocked is red, a cancelled one grey, the same as the row's mark. |
| `Mark` | The flat mark, 16 to 47 px. |
| `Mark3D` | The glass mark, 48 px and up. |
| `Wordmark`, `Lockup` | The name. NEXT is always there, in sunset. Keep one mark-layer of clear space around it. |
| `Working` | Something is thinking or busy. `variant="line"` once per chat, the default in rows. Do not use a spinner. |
| `Handover` | The moment a new chat opens: two seconds, ending on the resting mark. Nothing waits for it. |
| `Reveal` | The start-up animation. It plays once per browser session and is mounted in `main.ts` only. |
| `Overlay` | A picture or preview shown over the dimmed app. |

## Status

A status is a shape and a colour, not a coloured word. The parts are in `web/src/lib/ui/status/`,
exported from the library's `index.ts`.

| Component | Use it for |
| --- | --- |
| `Status` | Every status. Give it a `state`; it draws the glyph or the sign and names it for a screen reader. `label` replaces the default words. `written` writes the words beside the mark. `embedded` inside a row that is itself a button or a link. |
| `GitIcon` | Whether work reached GitHub. Its states, names and colours are in `lib/ui/gitStates.ts`. It stands in for the check of finished work. |
| `SlideOut`, `Sign` | A sign and its label, for a sign that is not one of the states. |
| `HeaderCount` | The count in the header: one sign per kind present with the number inside, blocked first. The shape of each kind is a prop. |
| `correction`, `playCorrection` | The correction gesture, as an attachment keyed on a value or a call. |

- Settled (done, locked, connected, cancelled): a grey glyph. Finished work is quiet.
- In motion (working, waiting, in review, sent back, check failed, offline, warning): a plain coloured glyph with a tooltip. Offline is amber, never red. A warning is the amber asterisk and is never counted in the header.
- Wants a person: a solid sign whose label slides out on hover or keyboard focus. The amber triangle with "!" is waiting on you. The red stop sign is blocked. Keep a label to 26 characters, "status · cause".
- One status per row, in one column on the right. The most serious wins and the rest goes in its name (`combine` in `web/src/statusMap.ts`).
- Write the words out only where the status is the subject: a question card, a page heading, a summary line. Never tint them. A value inside a sentence follows the same rule: `<Status written>` for the amber or red case, plain text for the ordinary one. Colour stays on real data: a timer, a percentage, a diff's + and −, the key of a chart.
- A screen does not pick a glyph or a colour. `web/src/statusMap.ts` turns the app's state strings into states; add a mapping there.
- An action is not a status. A control that stops running work is `Stop`, in grey. Red is for work that failed or is blocked, and `danger` for a control that removes something for good.
- A turn at work is the mark, what it is doing and the stop. Nothing in it is coloured but the mark.
- The correction gesture is for a thing that came back changed, once. Not for loops, lists that update on their own, hover, focus or errors.
- The drawings are in `status/icons.ts`, from `design/svg/icons/`. Change a glyph there and nowhere else.

## Motion

- Motion says something: work in hand, light rising, a correction. Nothing moves for decoration.
- Pills respond in 180 ms. Overlays fade in 160 ms.
- Every `Working` mark shares one clock, so a list breathes together. It pauses off screen and in a hidden tab.
- A panel that slides out of an edge uses `--slide-open` and `--slide-close`: 340 ms in, 240 ms back. Questions and the project list do.
- Everything has a still state under `prefers-reduced-motion`. Add one for anything new.

## Before you add something

1. Look for it in `web/src/lib/ui/index.ts`.
2. If a screen needs a variation, add a prop to the component, not a second copy in the screen.
3. New colours, radii and shadows go in `app.css` as tokens, in both themes.
4. A screen's `<style>` is layout: where a part sits, how wide it is, what it does on a phone. To place a library part, give it a `class` and write `:global(.that-class)`. Do not restyle `.btn`, `.surface`, `.segments`, `.eyebrow` or `.field` in a screen: if the look must change, it is a prop.
5. A new part is drawn in `design/system.html` first, then built in `web/src/lib/ui/`.
