<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert'
  import CircleCheck from '@lucide/svelte/icons/circle-check'
  import LoaderCircle from '@lucide/svelte/icons/loader-circle'
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert'
  import { levelLabels, type Level } from './attention'

  // Colour says how urgent; the icon says what kind: a circle for a project
  // waiting on you, a triangle for a settings problem. A dot is the roll-up.
  let { level, kind = 'dot', size = 'row', label, decorative = false }: {
    level: Level
    kind?: 'dot' | 'project' | 'settings'
    size?: 'row' | 'inline'
    label?: string
    /** Inside a control that already describes the state (aria-describedby). */
    decorative?: boolean
  } = $props()

  let text = $derived(label ?? levelLabels[level])
  let px = $derived(size === 'row' ? 18 : 13)
</script>

<span class={['badge', kind, size, level]} title={text}
  role={decorative ? undefined : 'img'} aria-label={decorative ? undefined : text} aria-hidden={decorative || undefined}>
  {#if kind === 'settings'}
    <TriangleAlert size={px}/>
  {:else if kind === 'project'}
    {#if level === 'blue'}
      <LoaderCircle size={px} class="spin"/>
    {:else if level === 'green'}
      <CircleCheck size={px}/>
    {:else}
      <CircleAlert size={px}/>
    {/if}
  {/if}
</span>

<style>
  .badge { --tone: var(--muted); display: inline-grid; place-items: center; flex: none; color: var(--tone) }
  .red { --tone: var(--red) }
  .amber { --tone: var(--amber) }
  .blue { --tone: var(--accent) }
  .green { --tone: var(--green) }
  .row { width: 22px; height: 22px }
  .inline { width: 14px; height: 14px }
  .badge :global(svg) { stroke-width: 2.1 }
  /* Alert shapes get a soft fill of their own colour; marks stay solid. */
  .project.amber :global(svg), .project.red :global(svg), .project.green :global(svg),
  .settings :global(svg) { fill: color-mix(in srgb, var(--tone) 18%, transparent) }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--tone) }
  .dot.none { background: transparent; box-shadow: inset 0 0 0 1.5px var(--muted) }
</style>
