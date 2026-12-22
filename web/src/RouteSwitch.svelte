<script lang="ts">
  import { api, message, type Delivery } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Checkbox } from './lib/ui'
  import Dialog from './Dialog.svelte'
  import ModelPick from './ModelPick.svelte'

  // The operator's pick for a seat applies from that seat's next step for
  // the rest of the sprint, over the planner's and the preset's. A turn in
  // progress finishes unless the operator stops it to continue on the pick.
  // The picker opens in a dialog; the link stays one line wherever it sits.
  let { run, delivery }: { run: string; delivery: Delivery } = $props()
  let open = $state(false)
  let role = $state<'PLN' | 'DEV' | 'REV'>('DEV')
  let unit = $state('')
  let provider = $state<'claude' | 'codex' | 'opencode'>('codex')
  let model = $state('')
  let effort = $state('')
  let now = $state(false)
  let busy = $state(false)
  let error = $state('')
  let done = $state('')
  let units = $derived(delivery.units?.filter(u => u.state !== 'done') ?? [])
  let seats = $derived((delivery.planner ? ['PLN', 'DEV', 'REV'] : ['DEV', 'REV']) as ('PLN' | 'DEV' | 'REV')[])
  // OpenCode edits; a read-only report unit needs inspection tools it lacks.
  let opencode = $derived(role === 'DEV' && !(unit && units.find(u => String(u.id) === unit)?.kind === 'report'))

  async function save() {
    if (busy || !model) return
    busy = true
    error = ''
    try {
      const reply = await api<{ stopping?: boolean }>('/runs/' + run + '/route',
        { role, unit: role === 'DEV' && unit ? Number(unit) : null, provider, model, effort, now }, AbortSignal.timeout(15000))
      done = reply.stopping ? 'Stopping the current step to continue on it.' : 'Applies from its next step.'
      now = false
      open = false
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<span class="route">
  <button class="link" onclick={() => { open = true; done = ''; error = '' }}>Switch model</button>
  {#if done}<small class="dim" role="status">{done}</small>{/if}
</span>

{#if open}
  <Dialog title="Switch model" close={() => { if (!busy) open = false }}>
    <div class="body" role="group" aria-label="Switch model">
      <div class="row wrap">
        <select aria-label="Seat" bind:value={role}>
          {#each seats as seat (seat)}<option value={seat}>{seat}</option>{/each}
        </select>
        {#if role === 'DEV' && units.length}
          <select aria-label="Unit" bind:value={unit}>
            <option value="">Every unit</option>
            {#each units as u (u.id)}<option value={String(u.id)}>Unit {u.id}{u.kind === 'report' ? ' · report' : ''}</option>{/each}
          </select>
        {/if}
      </div>
      <ModelPick bind:provider bind:model bind:effort label={'Model for ' + role} {opencode}/>
      <Checkbox bind:checked={now}>Stop its running step and continue on this model</Checkbox>
      <p class="small dim">Applies from the seat's next step for the rest of the sprint.</p>
    </div>
    {#snippet footer()}
      {#if error}<p class="alert small" role="alert">{error}</p>{/if}
      <div class="actions">
        <Button disabled={busy} onclick={() => { open = false }}>Cancel</Button>
        <Button variant="primary" disabled={busy || !model} onclick={save}>{busy ? 'Saving…' : 'Use for the rest of the sprint'}</Button>
      </div>
    {/snippet}
  </Dialog>
{/if}

<style>
  .route { display: inline-flex; flex-wrap: wrap; gap: 4px 10px; align-items: center; justify-self: start }
  .body { display: grid; gap: 12px }
  .row { display: flex; gap: 6px; align-items: center }
  .row select { min-width: 0; flex: 1 1 8em }
  .actions { padding: 12px 18px; border-top: 1px solid var(--line) }
  p.alert { padding: 6px 18px 0 }
</style>
