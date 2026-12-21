<script lang="ts">
  import type { Snippet } from 'svelte'
  import './status.css'
  import { slideOut, type Side } from './slideOut'
  import type { Shape } from './icons'

  // A sign whose label slides out on hover (after 90 ms) or keyboard focus,
  // over what is next to it, away from the panel edge. Escape shuts it.
  let { label, name = label, tone = 'warn', shape = 'triangle', size = 18, dir = 'auto', embedded = false,
    open = false, count = false, digits = 1, onclick, children, class: extra, ...rest }: {
    /** The words that slide out: at most 26 characters, "status · cause". */
    label: string
    /** The accessible name, when it says more than the label has room for. */
    name?: string
    tone?: 'warn' | 'stop'
    shape?: Shape
    size?: 14 | 16 | 18 | 20 | 22
    /** Which way the label opens. Auto: away from the nearest panel edge. */
    dir?: Side
    /** Inside another control: not a button itself, and it opens with that control's focus. */
    embedded?: boolean
    /** Held open. */
    open?: boolean
    /** A number stands in place of the mark. */
    count?: boolean
    /** How many digits the number has: two are set smaller. */
    digits?: number
    onclick?: (event: MouseEvent) => void
    children: Snippet
    class?: string
    [key: string]: unknown
  } = $props()
</script>

<svelte:element this={embedded ? 'span' : 'button'} {...rest}
  class={['sig', 'sig--' + tone, 'sig--' + shape, size !== 18 && 'sig--' + size,
    { 'sig--l': dir === 'l', 'sig--embedded': embedded, 'sig--count': count, 'sig--n2': count && digits > 1, 'is-open': open }, extra]}
  type={embedded ? undefined : 'button'} role={embedded ? 'img' : undefined} aria-label={name}
  data-dir={dir} {onclick} {@attach slideOut}>
  {@render children()}
  <span class="sig-l" aria-hidden="true"><span>{label}</span></span>
</svelte:element>
