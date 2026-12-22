<script lang="ts">
  import type { ClassValue } from 'svelte/elements'

  // Progress is light rising: a 2 px sunset line on a hairline. Give it `value` and `max`, or the
  // `steps` of a run, one segment each. The step in hand breathes unless the run is `paused`.
  // The step a run halted on leaves the sunset for the status colours: `stopped` is red, where
  // work stopped and wants a person; `cancelled` is the settled grey, where someone called it off.
  // `paused` is amber: the step waits on a person, as at a usage limit, and nothing failed.
  type Step = { state: 'done' | 'active' | 'stopped' | 'cancelled' | 'skipped' | 'pending' | 'paused' | (string & {}); title?: string }
  let { label, value, max, steps, text, paused = false, class: klass }: {
    label: string
    value?: number
    max?: number
    steps?: Step[]
    /** What a screen reader says in place of the two numbers. */
    text?: string
    paused?: boolean
    class?: ClassValue
  } = $props()
  let total = $derived(max ?? steps?.length ?? 1)
  let now = $derived(value ?? steps?.filter(step => step.state === 'done').length ?? 0)
</script>

<div class={['bar', { paused, stepped: !!steps }, klass]} role="progressbar" aria-label={label}
  aria-valuenow={now} aria-valuemax={total} aria-valuetext={text}>
  {#if steps}
    {#each steps as step}<span class={step.state} title={step.title}></span>{/each}
  {:else}
    <span class="done" style:flex-grow={now}></span><span style:flex-grow={Math.max(0, total - now)}></span>
  {/if}
</div>

<style>
  .bar { display: flex; height: 2px; background: var(--line) }
  .stepped { gap: 3px; background: none }
  .bar span { flex: 1 1 0; background: var(--line) }
  .bar:not(.stepped) span { flex-basis: 0 }
  .bar .done { background: var(--sunset) }
  .bar .active { background: var(--sunset) }
  /* Where a run halted is a status, so it agrees with the row's own mark: the red of the stop
     sign, or the grey of the cancelled cross. */
  .bar .stopped { background: var(--danger) }
  .bar .cancelled { background: var(--settled) }
  .bar .paused { background: var(--amber-fill) }
  .bar .skipped { background: none; border-top: 2px dotted var(--line-2) }
  @media (prefers-reduced-motion: no-preference) {
    .bar:not(.paused) .active { animation: breathe 2.4s var(--ease-in-out) infinite }
  }
  @keyframes breathe {
    0%, 100% { opacity: .34 }
    40%, 60% { opacity: 1 }
  }
</style>
