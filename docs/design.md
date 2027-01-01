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

## Standards

The examples live in [the design sheet](../design/system.html#parts). In the tables, D means the
design source, A the established app pattern, and S the consolidation standard.

### Controls

| Standard | Value | Carried by | Source |
| --- | --- | --- | --- |
| Control heights | Three, like the pill. 28 in a line of text or a dense row. 34 in a toolbar, 36 at 860 px and narrower. 38 in a form. | `--control-height` and `--field-height: 38px` in `app.css`. `.page-toolbar`, `.page-tools` and `.pane-bar` set the field height to the control height for what they hold. | D, exact 38 is S |
| Text field | Well surface, `--line-2` edge, radius 9, 13 px at weight 420, 12 px side padding, 38 high. A textarea has the same look, at least 5em. Label 13 px at 500, 7 px above the control, 4 px when `dense`. Hint 12 px in `--dim`. | The `input` and `textarea` rules in `app.css`, inside `Field` | D |
| Search | A text field with the magnifier at the left, text starting at 32 px, and a clear button once filled. | `Search` | A |
| Select | Always `Picker`: the drawn face, the value cut with an ellipsis, the 14 px chevron in `--dim`. `size="sm"` is 28 high at 12 px. `wrap` may grow past 38. `PickerButton` has the same face. No bare select in a screen. | `Picker`, `PickerButton` | D, `sm` is S |
| Button | Pill, 34 high. `sm` 28 in rows, `lg` 40 on a first-run screen, `field` 38 beside a field, `round` for an icon. At least 36 at 600 px and narrower. One `primary` per view. A text action is `class="link"`, an icon-only action `class="icon"`. | `Button`, `Stop`, and `.link` and `.icon` in `app.css` | D |
| Checkbox | The browser's box, 16 px, in blue, with its words as the label, 8 px apart. As a line of its own in a list of options it is 30 high, 36 at 600 px and narrower. | `Checkbox` | D, line height is S |
| Segmented | 32 high. `fill` is full width and 40 high, for a dialog or a form. Two or three choices. | `Segmented` | D |
| Slider | 32 high, at most 360 wide, the value at the right in tabular figures. | `Empty` | Nothing to show in this place: an icon and a heading when it is the whole page, one line of what to do, one button. Also the line that stands there while content loads. `column` for an empty column of a board. |
| `Tag` | A word that says what kind of thing a row is: a role, a harness, Active dev. `tone` is `accent` or `warn`. `count` is the number beside a tab's name. A state is a `Status`, not a tag. |
| `Slider` | A |
| States | Hover: the edge of an outlined control turns `--dim`, an icon or a row takes `--hover`. Focus: a field gets the blue edge and a 3 px `--blue-wash`, anything else the 2 px blue outline at 2 px. Chosen: `aria-pressed` or `aria-current`, blue or raised. Disabled: opacity .48 and the default cursor. Invalid: `aria-invalid="true"` gives the `--danger` edge and a 3 px `--danger-wash`. Changes take 180 ms. | Global rules in `app.css` | D and A, invalid is S |

The form height is 38 px, not a 0.8 px reduction everywhere. That reduction
applies only to fields that started at 38.8 px. These other changes are intended:

- The DevOps model search goes from 43.6 to 38 px on phones. Its text stays 16 px.
- The Research size fields, the Research report follow-up, and the Server chat
  file limits no longer use toolbar sizing outside a toolbar. They go from 34
  to 38 px on desktop and from 36 to 38 px in a narrow window.

### Layout

| Standard | Value | Carried by | Source |
| --- | --- | --- | --- |
| Page shell and widths | Toolbar (title, actions, search, one filter), tabs, body. Standard: content at most 1000 px, centered. Full: `full`, with the reason in a comment. | `WorkspacePage`, `--page-width` | Decision #104 |
| Tabs | Spaced capitals at 11 px, 38 high, 26 px apart (18 at 760 px and narrower), a 2 px blue underline on a hairline. They sit in the page's `tabs` slot. | `Tabs`, `NavItem` | D |
| Toolbar and filter row | One row that wraps. `--tool-gap` (10 px) between controls, `--section-gap` under the row. Order: search, pickers, switch, then actions at the right end. Search grows from 210 px to `--search-width`. A picker is 160 to 260 px. A filter is named by its `aria-label`; a visible `Field dense` label only where filters would read alike. | `.page-tools` in `app.css` | A, sizes are S |
| Form rows | `.fields`: one column, 18 px apart. `.pair`: two fields side by side, 12 px apart, one column by itself when each would be under 158 px. `.actions`: at the right, 10 px apart, the primary last. An error is `.alert` above the actions. | Classes in `app.css` | A |
| Two-column settings | `.page-columns`: two columns, `--section-gap` apart, tops aligned, one column once the page's content is narrower than 720 px. The ratio is the page's, through `--columns`. | `.page-columns` in `app.css`; `.page-content` is the size container | S |
| Card | Panel surface, hairline, radius 13, lit top edge, `--lift-1`. Padding inside is `--panel-padding`. `pad` for a stacked record. | `Card` | D |
| List row | 42 high at least, 8 by 16 px padding, a hairline between rows, the name at 13.5 px, one line of detail at 12 px, one status in an 18 px column at the right. | `ListRow` in `ul.list-rows` | D |
| Table | Full width, 13 px (12 at 600 px and narrower). Head 12 px at 500 in `--dim`, left. Cells 8 px padding with a hairline under each row. Numbers tabular and, with `.num`, at the right. Row headers keep the body style. | `.table` in `app.css` | S |
| Dialog | Centered by the browser's modal, so it follows the window (Decision #107). 520 px wide, `wide` 660, `large` 1500 by 92dvh. Radius 14, `--line-2` edge, `--lift-2`, the scrim, a 160 ms fade when motion is enabled. | `Dialog` | A |
| Drawer and slide-out | Full height, `--drawer-width` (440 px), `--bg`, a lighter scrim. From the right by default, `drawer="left"` from the left. The Questions panel is 340 to 470 px in the page. All slide in over 340 ms and back over 240 ms (`--slide-open`, `--slide-close`), without sliding under reduced motion. | `Dialog` | Decision #95 |
| Spacing | Page side `--gutter`. Between sections and cards `--section-gap`. Inside a card `--panel-padding`. Between controls `--tool-gap`. Between fields 18 px. Elsewhere 2, 4, 6, 8, 10, 12, 16, 20 or 24 px. Radius 9 for a control, 13 for a card, 14 for a dialog, 999 for a pill. Breakpoints: 600 px for a phone, 860 px for a narrow window. | Tokens in `app.css` | D, the scale is S |
| Type | Body 14 on 1.5. Controls and card text 13. Small and meta 12. Labels 11 in spaced capitals. Codes in mono at 12. Page title 20, `h2` 18, `h3` 15. No half sizes in new code. | `app.css` | D |

Use Inter for text and JetBrains Mono for codes and commands. Headings use `t-h1`, `t-h2` and
`t-h3`; small text uses `t-small`. Role codes (`DEV`, `PLN1`) are spaced. Operator text stays short.

A standalone search directly above the project list or jobs list uses the
list's full width. Rows with other controls keep the toolbar search cap.

### Deliberate exceptions

- `QuickStart.svelte` is anchored to the chat intro rather than centered in the window.
- `Lightbox.svelte` is always dark and has its own controls.
- The composer and DevOps box use bare textareas inside their own slabs. The composer's borderless attachment combobox is part of that slab, not a standalone field.
- Phone answer actions in `CardOutcome`, `DecisionActions`, `LiveQuestion` and the Questions panel keep their 40 or 44 px touch heights.
- The Markdown reader and a flag's answer keep their 680 and 660 px reading measures, not alternative page widths.
- The vendored MD Converter is outside these rules. The surrounding Subfloor toolbar uses them.

## Components

| Component | Use it for |
| --- | --- |
| `Button` | Any action. `variant="primary"` is the blue pill with dark text: one per view. Default is the outlined pill, `quiet` recedes, `danger` removes something for good. `size="sm"` in rows, `lg` on a first-run screen, `field` beside an input. `round` is an icon alone and needs an `aria-label`. With `href` it is a link. |
| `Stop` | Stopping a run, a job, a check or a research run. The quiet pill with the stop square: grey at rest, ink on hover, never red. `label` when "Cancel" is not the word, `stopping` once it has been asked, `confirming` for the second press where a stop is asked twice. |
| `Segmented` | A switch between two or three views or modes (Chat / Review, Ask / Build). `fill` in a dialog or a form: full width. |
| `ChoiceCards` | Two to four things to begin with, side by side, two by two in a dialog or on a phone: an icon, a name and one short line each, centred. The chosen one is blue. |
| `QuickIcon` | The picture of a quick start: 44 px on its card, 30 on its dialog, 16 to 20 beside a chat's name. The mark's plates, the action in ink, one piece in sunset. Put `qi-host` on the control around it and it moves once when pointed at. A new task draws its icon in this family (`quickIcons.ts`). |
| `Tabs`, `NavItem` | The sections of a page, and the header navigation: spaced capitals, blue underline. |
| `Card` | A raised panel that groups content. `pad` adds the standard padding. `as="details"` is a card that opens. |
| `SectionLabel` | The spaced-capitals label above a section or a column. |
| `GroupLabel` | The label over one group inside a list or a column, such as one stream's records: the spaced label, the group's `count`, a hairline to the edge. One per group; the rows under it do not repeat it. A lone group that the page already names goes without. `as` is the heading level. |
| `RoleCode` | A role or unit code in mono. `live` when that role is working. |
| `Ripple` | The glow behind an agent's icon on its card: `tone` sky for working, sea for a shared seat in use, amber for queued, grey for paused or draining. `live` sends one soft wave through it every 2.6 s. First child of a positioned card, with the card's content lifted over it. |
| `Field` | A labelled input with its hint. The label is a string or a snippet; `for` when the input is not its direct child. `dense` in a packed form. |
| `Search` | A searchable list or view. Give the input an accessible name; bind `value` to the query. Clearing returns focus to the input. Keyboard handlers and attributes go to the input. |
| `Picker` | One record from a list: a conversation, a feature, a stream. The browser's select does the choosing and the closed state is drawn: `selected` defaults to the chosen option’s text. Give it a `label` unless a `Field` or label already names it. Use `wrap` for a long choice in a form. |
| `PickerButton` | The picker's closed face as a button, where choosing opens a list of whole rows that a select would flatten to text: the DevOps chats on a phone. `label` says what opens. |
| `ConversationRow` | One chat in a history list: the title cut after two lines, one status in the column down the right, a `meta` line. `current` is the one in view, raised. `as="div"` for a row that opens nothing, such as the chat being drafted. |
| `ListRow` | One row of a list inside a `Card`: a machine, a project, a thing that waits. The name, its `codes` in mono, one line of `detail` (`mono` for a path), a `note` for a second name, one status at the right end. Put the rows in `<ul class="list-rows">`. With `onclick` it is a button, with `href` a link. `quiet` for one that is only listed. |
| `Empty` | Nothing to show in this place: an icon and a heading when it is the whole page, one line of what to do, one button. Also the line that stands there while content loads. `column` for an empty column of a board. |
| `Tag` | A word that says what kind of thing a row is: a role, a harness, Active dev. `tone` is `accent` or `warn`. `count` is the number beside a tab's name. A state is a `Status`, not a tag. |
| `Slider` | A value on a scale, such as a percentage in steps of 5. `format` writes the value beside the track. |
| `Checkbox` | An on or off choice in a form, with its words. Without children it is the bare box for a row that has its own label. `bind:group` and `value` pick from a list. |
| `ProgressLine` | Sprint and run progress: the 2 px sunset line. Never a thick bar, never blue. A step that failed or is blocked is red, a cancelled one grey, the same as the row's mark. |
| `Mark` | The flat mark, 16 to 47 px. |
| `Mark3D` | The glass mark, 48 px and up. |
| `Wordmark`, `Lockup` | The name. NEXT is always there, in sunset. Keep one mark-layer of clear space around it. |
| `Working` | Something is thinking or busy. `variant="line"` once per chat, the default in rows. Do not use a spinner. |
| `Handover` | The moment a new chat opens: two seconds, ending on the resting mark. Nothing waits for it. |
| `Reveal` | The start-up animation. It plays once per browser session and is mounted in `main.ts` only. |
| `LeadFields` | The provider, model and effort of one lead or fallback, in `web/src/LeadFields.svelte`. `ModelPicker` puts it in a dialog under the four presets. Every screen that names a model uses one of the two, and the choices are the live lists. |
| `WorkspacePage` | Page shell in `web/src/WorkspacePage.svelte`. Use the toolbar and the `tabs` slot, and only opt into `full` with a reason. |
| `Dialog` | Every modal and drawer. Use its width variants rather than styling the dialog in a screen. |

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
- Every `Working` mark shares one clock, so a list breathes together. It pauses off screen and in a hidden tab.
- Everything has a still state under `prefers-reduced-motion`. Add one for anything new.

## Before you add something

`npm test` in `web` checks screens for bare selects, hand-built search inputs, dialogs and empty states, unstyled tables
and dialog width rules. The browser suites also measure the shared control heights on the active page
or modal, using `controls(page)`.

1. Look for it in `web/src/lib/ui/index.ts`.
2. If a screen needs a variation, add a prop to the component, not a second copy in the screen.
3. New colours, radii and shadows go in `app.css` as tokens, in both themes.
4. A screen's `<style>` is layout: where a part sits, how wide it is, what it does on a phone. To place a library part, give it a `class` and write `:global(.that-class)`. Do not restyle `.btn`, `.surface`, `.segments`, `.eyebrow` or `.field` in a screen: if the look must change, it is a prop.
5. A new part is drawn in `design/system.html` first, then built in `web/src/lib/ui/`.
