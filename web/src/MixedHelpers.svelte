<script lang="ts">
  import { untrack } from 'svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { workloads, type Lead } from './models.svelte'
  import { helperChoices, helperLabel, fallbackLabel, matchesGrant, sameChoice, type HelperChoice, type HelperGrant } from './mixed'

  let { lead, switching, current, apply, close, onChooseLead }: {
    lead: Lead; switching: boolean; current?: HelperGrant
    apply: (grant?: HelperGrant) => void; close: () => void; onChooseLead: () => void
  } = $props()

  const initial = untrack(() => ({ lead, choices: helperChoices() }))
  let selected = $state<HelperChoice['workload'][]>(untrack(() => initial.choices
    .filter(option => current?.choices.some(choice => sameChoice(choice, option))).map(option => option.workload)))
  let changed = $derived(!matchesGrant(initial, lead))
  let disabled = $derived(!selected.length || switching || changed || ws.stale)

  function allow() {
    if (disabled) return
    apply({ lead: initial.lead, choices: initial.choices.filter(choice => selected.includes(choice.workload)) })
  }
</script>

<Dialog title="Mixed helpers" {close}>
  {#snippet actions()}
    <HelpLink page="models" section="consult-other-models-during-a-build"/>
  {/snippet}
  <div class="fields small">
    <h3>DEV · {helperLabel(initial.lead)}</h3>
    {#if switching}
      <p class="warn">Pin the Codex lead first. Select Apply to chat to turn off automatic switching.</p>
      <div><button class="link" onclick={onChooseLead}>Choose lead model</button></div>
    {:else}
      {#if initial.choices.length}
        <p><strong>Up to 5 calls</strong> including repairs. DEV shares text for advice only. Charges may apply.</p>
      {/if}
      <div class="choices" role="group" aria-label="Allowed DEV presets">
        {#each initial.choices as choice}
          <label class={{ selected: selected.includes(choice.workload) }}>
            <input type="checkbox" bind:group={selected} value={choice.workload}/>
            <span>
              <strong>{workloads[choice.workload]}</strong>
              <span>{helperLabel(choice.expected)}</span>
              {#if choice.expected_fallback}<small>{fallbackLabel(choice.expected_fallback)}</small>{/if}
            </span>
          </label>
        {:else}
          <p>Save a Codex or Claude Code preset for DEV. Choose Quick fix or larger.</p>
        {/each}
        <button class="link" onclick={() => ws.navigate({ tab: 'Settings', settings: 'presets', preset: 'quick' })}>Edit presets</button>
      </div>
    {/if}
  </div>
  {#snippet footer()}
    {#if changed}<p class="warn small" role="status">Models changed. Reopen Mixed helpers.</p>{/if}
    {#if ws.stale}<p class="warn small" role="status">{ws.syncMessage}</p>{/if}
    <div class="actions">
      {#if current}<button class="link" onclick={() => apply()}>Turn off</button>{/if}
      <button class="btn" onclick={close}>Cancel</button>
      <button class="btn primary" {disabled} onclick={allow}>Allow for this Build</button>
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
  input { margin: 2px 0 0; width: 16px; height: 16px; flex: none; accent-color: var(--accent) }
  span span, small { display: block; color: var(--soft); font-size: 12px; font-weight: 400 }
  .choices .link { justify-self: end; font-size: 12px }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  .warn.small { padding: 8px 18px }
  .actions .link { margin-right: auto }
  @media (max-width: 400px) {
    .actions { padding: 10px; gap: 6px }
    .btn { padding-inline: 8px }
  }
</style>
