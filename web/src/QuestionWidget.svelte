<script lang="ts">
  import Close from '@lucide/svelte/icons/panel-right-close'
  import Open from '@lucide/svelte/icons/panel-right-open'
  import Down from '@lucide/svelte/icons/chevron-down'
  import Up from '@lucide/svelte/icons/chevron-up'
  import { Sign, Status } from './lib/ui'
  import { plural } from './questions'
  import { compact } from './viewport.svelte'

  // How many questions are open, and the way in and out of the panel: one
  // control, at the panel's edge while it is out and on the message box while
  // it is folded.
  let { open, unsent, out, onclick }: { open: number; unsent: number; out: boolean; onclick: () => void } = $props()
  let Icon = $derived(compact.current ? out ? Down : Up : out ? Close : Open)
  let what = $derived(open ? plural(open, 'question') + ' open' + (unsent ? ', ' + unsent + ' not sent' : '') : 'Nothing open')
</script>

<button type="button" class="widget" aria-expanded={out} {onclick}
  aria-label={what + '. ' + (out ? 'Fold the questions away' : 'Show the questions')} title={out ? 'Fold away (Esc)' : what}>
  <Icon size={16}/>
  {#if open}
    <span class="sig sig--warn sig--triangle sig--20" aria-hidden="true"><Sign shape="triangle" count={open}/></span>
  {:else}<Status state="done" size="heading" decorative/>{/if}
</button>

<style>
  .widget {
    display: inline-flex; align-items: center; gap: 6px; flex: none; height: 32px; padding: 0 5px 0 9px; border-radius: 999px; color: var(--dim);
    border: 1px solid var(--line); background: var(--panel); box-shadow: var(--lit), var(--lift-1);
    transition: border-color .16s var(--ease-out), color .16s var(--ease-out), transform .18s var(--ease-settle);
  }
  .widget:hover { border-color: var(--dim); color: var(--ink) }
  .widget:active { transform: scale(.97) }
  @media (max-width: 860px) { .widget { height: 40px; padding: 0 8px 0 12px; gap: 7px } }
</style>
