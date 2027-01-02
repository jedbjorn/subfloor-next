<script lang="ts">
  import type { Run, Status } from './api'
  import { boardTitle, workLabel } from './delivery'
  import { pullState } from './gitWork'
  import { pullRequests } from './pullRequests.svelte'
  import { recordedExecution } from './timing'
  import { workspace as ws } from './workspace.svelte'
  import RunStatus from './RunStatus.svelte'
  import Hold from './Hold.svelte'
  import { Tag } from './lib/ui'

  let { item, state }: { item: Run; state: { status: Status; label?: string } } = $props()
  let latest = $derived(item.job_followup ?? item)
  let time = $derived(recordedExecution(latest.timing))
  let successor = $derived(item.board?.replaced_by)
  let stopped = $derived(state.status === 'cancelled' ? 'Cancelled' : state.status === 'blocked' ? 'Blocked' : state.status === 'failed' ? 'Failed' : '')
  let unverified = $derived(state.status !== 'verified' && (state.status !== 'cancelled' || !!item.worktree || !!item.delivery?.rounds.length))
  let pr = $derived(pullRequests.byRun[item.id])
  let ready = $derived(pr && !pr.merge?.merge && pullState(pr).state === 'ready')
</script>

<article class="assignment finished" data-work={item.id}>
  <button class="card" onclick={() => ws.openThread(item.conversation_id, latest.id)}>
    <RunStatus run={latest} {...state} size="dense" past={!!stopped} embedded/>
    <span>
      <strong>{boardTitle(workLabel(item))}</strong>
      {#if time || stopped || successor || unverified || ready || item.delivery?.yolo || item.job_followup}
        <span class="facts row wrap">
          {#if item.delivery?.yolo}<Tag>YOLO</Tag>{/if}
          {#if item.job_followup}<span>Job follow-up</span>{/if}
          {#if stopped}<span>{stopped}</span>{/if}
          {#if successor}<span>Replaced by Sprint #{successor.number}</span>{/if}
          {#if unverified}
            <Tag tone="warn">Unverified</Tag>
            {#if latest.status === 'verified'}<span>Dev changed</span>{/if}
          {/if}
          {#if ready}<Tag tone="accent">Ready to merge</Tag>{/if}
          {#if time}<span class="elapsed">{time}</span>{/if}
        </span>
      {/if}
    </span>
  </button>
  {#if item.delivery && !item.delivery.bot_pr && pullRequests.canResume(item)}
    <div class="row wrap"><Hold run={item}/></div>
  {/if}
</article>

<style>
  :global(.finished) + .finished { border-top: 1px solid var(--line) }
  .card { width: 100%; min-height: 40px; padding: 8px 5px; display: grid; grid-template-columns: auto minmax(0,1fr);
    gap: 7px; align-items: baseline; border-radius: 6px; text-align: left; overflow-wrap: anywhere }
  .card > :global(:first-child) { align-self: start; margin-top: 2px }
  .card:hover, .card:focus-visible { background: var(--hover) }
  strong { display: block; font-size: 13px; font-weight: 560; line-height: 1.35 }
  .facts { margin-top: 3px; gap: 3px 7px; font-size: 11.5px; color: var(--soft); line-height: 1.35 }
  .elapsed { color: var(--dim); font-variant-numeric: tabular-nums }
  @media (max-width: 600px) { .card { min-height: 44px } }
</style>
