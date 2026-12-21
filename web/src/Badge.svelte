<script lang="ts">
  import { Status } from './lib/ui'
  import { levelLabels, type Level } from './attention'
  import { activityState, settingsState } from './statusMap'

  // An attention badge, drawn in the status language. A project: the amber
  // triangle waits on you, the moving mark is running, the grey check is
  // finished. A settings problem: an amber mark is a warning, the red stop
  // sign has stopped work. A dot is the roll-up of everything below it.
  let { level, kind = 'dot', size = 'row', label, decorative = false }: {
    level: Level
    kind?: 'dot' | 'project' | 'settings'
    size?: 'row' | 'inline'
    label?: string
    /** Inside a control that already describes the state (aria-describedby). */
    decorative?: boolean
  } = $props()

  let text = $derived(label ?? levelLabels[level])
  let state = $derived(kind === 'settings' ? settingsState(level) : kind === 'project' ? activityState(level) : undefined)
</script>

{#if state}
  <span class={['badge', kind, size, level]} aria-hidden={decorative || undefined}>
    <Status {state} label={text} size={size === 'row' ? 'row' : 'dense'} embedded/>
  </span>
{:else}
  <span class={['badge', kind, size, level]} title={text}
    role={decorative ? undefined : 'img'} aria-label={decorative ? undefined : text} aria-hidden={decorative || undefined}></span>
{/if}

<style>
  .badge { --tone: var(--settled); display: inline-grid; place-items: center; flex: none }
  .red { --tone: var(--danger-fill) }
  .amber { --tone: var(--amber-fill) }
  .blue { --tone: var(--blue) }
  /* Finished work is quiet: the roll-up settles to grey. */
  .green { --tone: var(--settled) }
  .row { width: 22px; height: 22px }
  .inline { width: 16px; height: 16px }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--tone) }
  .dot.none { background: transparent; box-shadow: inset 0 0 0 1.5px var(--settled) }
</style>
