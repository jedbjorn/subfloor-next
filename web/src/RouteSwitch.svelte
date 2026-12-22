<script lang="ts">
  import { api, message, type Delivery } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button, Checkbox } from './lib/ui'
  import ModelPick from './ModelPick.svelte'

  // The operator's pick for a seat applies from that seat's next step for
  // the rest of the sprint, over the planner's and the preset's. A turn in
  // progress finishes unless the operator stops it to continue on the pick.
  let { run, delivery, compact = false }: { run: string; delivery: Delivery; compact?: boolean } = $props()
  let open = $state(false)
  let role = $state<'PLN' | 'DEV' | 'REV'>('DEV')
  let unit = $state('')
  let provider = $state<'claude' | 'codex'>('codex')
  let model = $state('')
  let effort = $state('')
  let now = $state(false)
  let busy = $state(false)
  let error = $state('')
  let done = $state('')
  let units = $derived(delivery.units?.filter(u => u.state !== 'done') ?? [])
  let seats = $derived((delivery.planner ? ['PLN', 'DEV', 'REV'] : ['DEV', 'REV']) as ('PLN' | 'DEV' | 'REV')[])

  async function save() {
    if (busy || !model) return
    busy = true
    error = ''
    done = ''
    try {
      const reply = await api<{ stopping?: boolean }>('/runs/' + run + '/route',
        { role, unit: role === 'DEV' && unit ? Number(unit) : null, provider, model, effort, now }, AbortSignal.timeout(15000))
      done = reply.stopping ? 'Stopping the current step to continue on it.' : 'Applies from its next step.'
      now = false
    } catch (e) {
      error = message(e)
    } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

{#if !open}
  <button class="link" onclick={() => { open = true; done = '' }}>Switch model</button>
{:else}
  <div class={['switch', { compact }]} role="group" aria-label="Switch model">
    <div class="row wrap">
      <select aria-label="Seat" bind:value={role}>
        {#each seats as seat (seat)}<option value={seat}>{seat}</option>{/each}
      </select>
      {#if role === 'DEV' && units.length}
        <select aria-label="Unit" bind:value={unit}>
          <option value="">Every unit</option>
          {#each units as u (u.id)}<option value={String(u.id)}>Unit {u.id}</option>{/each}
        </select>
      {/if}
    </div>
    <ModelPick bind:provider bind:model bind:effort label={'Model for ' + role}/>
    <Checkbox bind:checked={now}>Stop its running step and continue on this model</Checkbox>
    <div class="row wrap">
      <Button size="sm" disabled={busy || !model} onclick={save}>{busy ? 'Saving…' : 'Use for the rest of the sprint'}</Button>
      <button class="link" onclick={() => { open = false }}>Close</button>
    </div>
    {#if done}<p class="small dim" role="status">{done}</p>{/if}
    {#if error}<p class="alert small" role="alert">{error}</p>{/if}
  </div>
{/if}

<style>
  .switch { display: grid; gap: 6px; margin: 6px 0; position: relative; z-index: 1 }
  .switch.compact { flex-basis: 100% }
  .row { display: flex; gap: 6px; align-items: center }
</style>
