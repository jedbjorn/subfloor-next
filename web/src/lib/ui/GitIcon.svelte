<script lang="ts">
  import { gitStates, type GitState } from './gitStates'

  // How work stands with GitHub: a pull request glyph on its pastel, one shape
  // per state. `off` has no fill and a red cross at its corner: nothing failed,
  // the repository is not connected.
  let { state, label, size = 20, decorative = false }: {
    state: GitState
    /** The words, in place of the state's own. */
    label?: string
    size?: number
    /** Beside the same words, or inside a control that has them. */
    decorative?: boolean
  } = $props()
  let definition = $derived(gitStates[state])
  let words = $derived(label ?? definition.label)
</script>

<span class={['git-icon', definition.tone]} style:--gi={size + 'px'} data-git={state} role={decorative ? undefined : 'img'}
  aria-label={decorative ? undefined : words} aria-hidden={decorative || undefined} title={decorative ? undefined : words}>
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    {#if state === 'merged'}
      <circle cx="6" cy="6" r="3"/><circle cx="18" cy="18" r="3"/><path d="M6 21V9a9 9 0 0 0 9 9"/>
    {:else if state === 'off'}
      <circle cx="6" cy="18" r="3"/><circle cx="18" cy="6" r="3"/><path d="M6 3v12M18 9a9 9 0 0 1-9 9"/>
    {:else}
      <circle cx="6" cy="6" r="3"/><path d="M6 9v12"/>
      {#if state === 'ready'}
        <circle cx="18" cy="18" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/>
      {:else if state === 'unstable'}
        <circle cx="18" cy="18" r="3"/><path d="M18 11.5V11M18 6V5"/>
      {:else if state === 'missing'}
        <path d="M18 14v7M14.5 17.5h7M13 6h3a2 2 0 0 1 2 2v1"/>
      {:else if state === 'failed'}
        <path d="M18 4v10"/><path d="M18 20v.1" stroke-width="3.6"/>
      {:else}
        <circle cx="18" cy="18" r="3"/><path d="M18 11.5V15M21 3l-6 6M21 9l-6-6"/>
      {/if}
    {/if}
  </svg>
  {#if state === 'off'}
    <svg class="cross" viewBox="0 0 10 10" fill="none" stroke-linecap="round" aria-hidden="true">
      <path class="edge" d="M2.5 2.5l5 5M7.5 2.5l-5 5"/><path d="M2.5 2.5l5 5M7.5 2.5l-5 5"/>
    </svg>
  {/if}
</span>

<style>
  .git-icon {
    position: relative; display: inline-grid; place-items: center; flex: none; vertical-align: middle;
    width: var(--gi); height: var(--gi); border-radius: calc(var(--gi) * .3); color: var(--pr-ink); background: var(--pr-fill);
  }
  svg { display: block; width: 68%; height: 68% }
  .red { --pr-ink: var(--pr-red); --pr-fill: var(--pr-red-fill) }
  .yellow { --pr-ink: var(--pr-yellow); --pr-fill: var(--pr-yellow-fill) }
  .green { --pr-ink: var(--pr-green); --pr-fill: var(--pr-green-fill) }
  .purple { --pr-ink: var(--pr-purple); --pr-fill: var(--pr-purple-fill) }
  .grey { --pr-ink: var(--dim); --pr-fill: var(--pr-grey-fill) }
  .none { --pr-ink: var(--dim); --pr-fill: transparent }
  .none svg { width: 74%; height: 74% }
  .none .cross { position: absolute; right: -8%; bottom: -8%; width: 58%; height: 58%; stroke: var(--danger); stroke-width: 2 }
  /* The page shows around the cross, so it stays apart from the glyph under it. */
  .cross .edge { stroke: var(--git-on, var(--bg)); stroke-width: 4.5 }
</style>
