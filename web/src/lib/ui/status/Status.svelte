<script lang="ts">
  import './status.css'
  import { states, type StatusState } from './states'
  import type { Side } from './slideOut'
  import Sign from './Sign.svelte'
  import SlideOut from './SlideOut.svelte'
  import StatusIcon from './StatusIcon.svelte'

  // One status: a state in; glyph or sign, level, colour and words out.
  // Settled and in-motion states are a glyph with a tooltip. A state that
  // wants a person is a sign whose label slides out.
  let { state, label, name, size = 'row', dir = 'auto', embedded = false, live = true, open = false,
    decorative = false, written = false, onclick, class: extra }: {
    state: StatusState
    /** The words, in place of the state's own: the tooltip or the slide-out label. */
    label?: string
    /** The accessible name, when it says more than the label. */
    name?: string
    /** dense: tight rows. row: lists, cards, message footers. heading: beside a heading. */
    size?: 'dense' | 'row' | 'heading'
    dir?: Side
    /** Inside another control, such as a row that is itself a button. */
    embedded?: boolean
    /** The working mark moves. */
    live?: boolean
    open?: boolean
    /** Beside the same words written out: a glyph is hidden from assistive technology. */
    decorative?: boolean
    /** The status is the subject here (a question card, a page heading, a summary):
     *  the words are written out beside the mark, in the text's own colour. */
    written?: boolean
    onclick?: (event: MouseEvent) => void
    class?: string
  } = $props()

  let definition = $derived(states[state])
  let text = $derived(label ?? definition.label)
  let full = $derived(name ?? text)
</script>

{#if written}
  <!-- No white space between the mark and the words: the gap is the mark's margin. -->
  <span class={['st-written', extra]} data-status={state} data-level={definition.level}
    >{#if definition.shape}<span class={['sig', 'sig--' + (definition.tone === 'stop' ? 'stop' : 'warn'), 'sig--' + definition.shape,
      size === 'dense' ? 'sig--16' : size === 'heading' && 'sig--20']} aria-hidden="true"><Sign shape={definition.shape}/></span
    >{:else}<span class={['st', 'st--' + definition.tone, size === 'dense' && 'st--14', size === 'heading' && 'st--20']}
      aria-hidden="true"><StatusIcon name={definition.glyph} {live}/></span
    >{/if}<span class="st-words">{text}</span></span>
{:else if definition.shape && decorative}
  <!-- Beside the same words: the sign alone, with no label to slide out. -->
  <span class={['sig', 'sig--' + (definition.tone === 'stop' ? 'stop' : 'warn'), 'sig--' + definition.shape,
    size === 'dense' ? 'sig--16' : size === 'heading' && 'sig--20', extra]} aria-hidden="true"
    data-status={state} data-level={definition.level}><Sign shape={definition.shape}/></span>
{:else if definition.shape}
  <SlideOut label={text} name={full} tone={definition.tone === 'stop' ? 'stop' : 'warn'} shape={definition.shape}
    size={size === 'dense' ? 16 : size === 'heading' ? 20 : 18} {dir} {embedded} {open} {onclick}
    class={extra} data-status={state} data-level={definition.level}>
    <Sign shape={definition.shape}/>
  </SlideOut>
{:else}
  <span class={['st', 'st--' + definition.tone, size === 'dense' && 'st--14', size === 'heading' && 'st--20', extra]}
    role={decorative ? undefined : 'img'} aria-label={decorative ? undefined : full} aria-hidden={decorative || undefined}
    title={decorative ? undefined : full} data-status={state} data-level={definition.level}>
    <StatusIcon name={definition.glyph} {live}/>
  </span>
{/if}
