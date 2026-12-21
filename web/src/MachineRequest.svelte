<script lang="ts">
  import { Card, Status } from './lib/ui'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import { askDraft, hasDraft } from './drafts'
  import { timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { ready, requirements, type Environment, type Inventory, type RequestChange } from './environments'
  import { Button } from './lib/ui'

  let { inventory, busy, now, change, reload, configure }: {
    inventory: Inventory; busy: boolean; now: number
    change: (edit: RequestChange) => void; reload: () => void; configure: (target: Environment) => void
  } = $props()
  let request = $derived(inventory.request!)
  let pending = $derived(request.status === 'pending')
  let offered = $derived(inventory.environments.find(e => e.id === request.machine_id))
  let status = $derived(pending ? 'Waiting for owner' : request.status === 'blocked' ? 'Needs setup'
    : offered ? 'Offered · ' + offered.name : 'Past offer · detached')
  let summary = $derived(requirements(request, inventory.packs))
  let date = $derived(request.answered_at ?? request.requested_at)
  let setup = $derived(offered && ready(offered, inventory.packs, now))

  function ask() {
    askDraft('ADM', [
      'How should I set up and verify this dev target?',
      summary, request.note, status, request.answer && 'Owner’s answer · ' + request.answer,
    ].filter(Boolean).join('\n'))
  }
</script>

<Card as="section" pad class="machine-request" aria-label="Dev machine request">
  <div class="row wrap">
    <h3 class="grow">Dev machine request</h3>
    <div class="row when">
      <time class="dim small" datetime={date} title={timestamp(date, true)}>{timestamp(date)}</time>
      <button class="icon" aria-label="Refresh request" title="Refresh request" disabled={busy} onclick={reload}>
        <RefreshCw size={14} class={busy ? 'spin' : ''}/>
      </button>
    </div>
  </div>
  <div class="body">
    <div>
      <div class="row wrap">
        <strong><Status state={pending ? 'waiting' : request.status === 'blocked' ? 'blocked' : offered ? 'done' : 'stopped'} label={status} written/></strong>
        <span>{summary}</span>
      </div>
      {#if request.note}<p class="dim">{request.note}</p>{/if}
    </div>
    {#if request.answer}<p><strong>Owner’s answer</strong> · {request.answer}</p>{/if}
    {#if offered && setup}
      {#if offered.paused}<p class="warn">New builds and sprints paused for maintenance.</p>{/if}
      {#if !setup.ready}<p class="warn">{setup.detail}</p>{/if}
      {#if !offered.active}<p class="dim">Check {offered.name} before choosing Use for dev. Capacity is shared.</p>{/if}
    {/if}
  </div>
  <div class="row wrap">
    <button class="link" title="Open an editable Ask draft" onclick={ask}>
      {hasDraft('ADM') ? 'Open ADM draft' : 'Ask ADM'}
    </button>
    <div class="actions">
      {#if pending}
        <button class="link dim" disabled={busy} onclick={() => change({ action: 'cancel', inventory })}>Cancel request</button>
      {/if}
      <Button disabled={busy} onclick={() => change({ action: 'request', inventory })}>
        {pending ? 'Change request' : 'Ask again'}
      </Button>
      {#if offered && !offered.verify}
        <Button variant="primary" disabled={busy} onclick={() => configure(offered!)}>Set up check</Button>
      {:else if pending && ws.data!.is_owner}
        <Button onclick={() => ws.navigate({ admin: 'Server', target: request.project_id })}>Review on Server</Button>
      {/if}
    </div>
  </div>
</Card>

<style>
  :global(.machine-request) { padding-block: 10px 14px; border-color: var(--blue-edge); gap: 8px }
  .row, .body { font-size: 13px; row-gap: 2px }
  .actions, .when { margin-left: auto }
  .body { display: grid; gap: 5px }
  .link { min-height: 32px }
</style>
