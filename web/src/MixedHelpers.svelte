<script lang="ts">
  import { untrack } from 'svelte'
  import type { Role } from './api'
  import Dialog from './Dialog.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { workloads } from './models.svelte'
  import { helperChoices, helperLabel, fallbackLabel, sameChoice, stillSaved, type HelperChoice } from './mixed'
  import { Button, Checkbox } from './lib/ui'

  let { role, ask, current, apply, close }: {
    role: Role; ask: boolean; current?: HelperChoice[]
    apply: (choices?: HelperChoice[]) => void; close: () => void
  } = $props()

  const initial = helperChoices()
  let selected = $state<HelperChoice['workload'][]>(untrack(() => initial
    .filter(option => current?.some(choice => sameChoice(choice, option))).map(option => option.workload)))
  let changed = $derived(!stillSaved(initial))
  let disabled = $derived(!selected.length || changed || ws.stale)

  function allow() {
    if (disabled) return
    apply(initial.filter(choice => selected.includes(choice.workload)))
  }
</script>

<Dialog title="Mixed helpers" {close}>
  <div class="fields small">
    {#if initial.length}<p>{role} can ask these models for advice. They read the project and change nothing.</p>{/if}
    <div class="choices" role="group" aria-label="Allowed DEV presets">
      {#each initial as choice}
        <label class={{ selected: selected.includes(choice.workload) }}>
          <Checkbox bind:group={selected} value={choice.workload}/>
          <span>
            <strong>{workloads[choice.workload]}</strong>
            <span>{helperLabel(choice.expected)}</span>
            {#if choice.expected_fallback}<small>{fallbackLabel(choice.expected_fallback)}</small>{/if}
          </span>
        </label>
      {:else}
        <p>Save a preset for DEV first. Choose Quick fix or larger.</p>
      {/each}
      <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'presets', preset: 'quick' })}>Edit presets</button>
    </div>
  </div>
  {#snippet footer()}
    {#if changed}<p class="warn small" role="status">Models changed. Reopen Mixed helpers.</p>{/if}
    {#if ws.stale}<p class="warn small" role="status">{ws.syncMessage}</p>{/if}
    <div class="actions">
      {#if current}<button class="link" onclick={() => apply()}>Turn off</button>{/if}
      <Button onclick={close}>Cancel</Button>
      <Button variant="primary" {disabled} onclick={allow}>Allow for this {ask ? 'Ask' : 'Build'}</Button>
    </div>
  {/snippet}
</Dialog>

<style>
  .fields { gap: 14px; overflow-wrap: anywhere }
  .choices { display: grid; gap: 8px; grid-template-columns: minmax(0,1fr) }
  label { display: flex; gap: 10px; align-items: flex-start; cursor: pointer; border: 1px solid var(--edge);
    border-radius: 9px; background: var(--canvas); padding: 9px 12px }
  label:hover, .selected { border-color: var(--accent) }
  .selected { background: var(--selection) }
  label :global(input) { margin-top: 2px }
  span span, small { display: block; color: var(--soft); font-size: 12px; font-weight: 400 }
  .choices .link { justify-self: end; font-size: 12px }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  .warn.small { padding: 8px 18px }
  .actions .link { margin-right: auto }
  @media (max-width: 400px) {
    .actions { padding: 10px; gap: 6px }
    .actions :global(.btn) { padding-inline: 8px }
  }
</style>
