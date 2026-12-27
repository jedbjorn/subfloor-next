<script lang="ts">
  import Check from '@lucide/svelte/icons/check'
  import { api, message, type Decision, type Preference } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  let { item, inline = false }: { item: Decision | Preference; inline?: boolean } = $props()
  let personal = $derived(!('status' in item))
  let proposed = $derived('status' in item && item.status === 'proposed')
  let busy = $state(false)
  let disabled = $derived(busy || ws.stale)
  let error = $state('')

  async function act(action: 'accept' | 'defer' | 'useful' | 'reject') {
    if (disabled) return
    busy = true
    error = ''
    const path = (personal ? '/preferences/' : '/decisions/') + item.id
    try {
      if (action === 'accept' || action === 'defer') await api(path + '/' + action, {})
      else await api(path + '/feedback', { positive: action === 'useful' })
    } catch (e) { error = message(e) } finally {
      await ws.refresh()
      busy = false
    }
  }
</script>

<div class="row wrap decision-actions">
  {#if proposed}
    <Button size="sm" {disabled} onclick={() => act('accept')}><Check size={14}/> Approve</Button>
  {:else}
    <Button size="sm" variant="quiet" disabled={disabled || item.positive} aria-pressed={item.positive}
      title="Tell Jev this is useful" onclick={() => act('useful')}>
      {#if item.positive}<Check size={14}/>{/if}Useful
    </Button>
  {/if}
  <Button size="sm" variant="quiet" {disabled} onclick={() => act('reject')}
    title={proposed ? 'Reject proposal' : 'Retire immediately and send feedback to Jev'}>Reject</Button>
  {#if inline && proposed}
    <Button size="sm" variant="quiet" {disabled} onclick={() => act('defer')} title="Review later in Decisions">Defer</Button>
  {/if}
</div>
{#if error}<p class="alert small" role="alert">{error}</p>{/if}

<style>
  .decision-actions { gap: 4px }
  @media (max-width: 600px) { .decision-actions :global(.btn) { min-height: 40px } }
</style>
