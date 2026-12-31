<script lang="ts">
  // What a role proposed on its message, with Open, so a form nobody saw or
  // a dismissed one is never lost. And what started from it: a form the
  // person sent, or a mini-sprint on their word, with its models and Stop.
  import Play from '@lucide/svelte/icons/play'
  import { subagentCount } from './team'
  import { active, api } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { workLabel } from './delivery'
  import Cancel from './Cancel.svelte'
  import MergeQuestion from './MergeQuestion.svelte'
  import { pullRequests } from './pullRequests.svelte'
  import RunStatus from './RunStatus.svelte'
  import { describeLead } from './models.svelte'
  import { Button, RoleCode } from './lib/ui'
  import { cardLine, launchKinds, type LaunchProposal } from './launchOptions'

  let { turn, proposal, open, disabled = false }: { turn: string; proposal: LaunchProposal; open: () => void; disabled?: boolean } = $props()
  let started = $derived(proposal.launched)
  let work = $derived(started && [...ws.data!.sprints, ...ws.data!.mini_sprints, ...ws.runs].find(run => run.id === started.id))
  let status = $derived(work?.status ?? started?.status)
  // The role started it in the chat, so this card is all there is to see it by.
  let mini = $derived(proposal.kind === 'mini-sprint')
  let waits = $derived(!started && !proposal.replaced && !mini)

  // On screen in a visible tab counts as looked at: it leaves Check in.
  $effect(() => {
    if (!waits || proposal.seen || ws.route.output || ws.route.review) return
    const look = () => { if (!document.hidden) void api('/runs/' + turn + '/launch-seen', {}).catch(() => {}) }
    look()
    document.addEventListener('visibilitychange', look)
    return () => document.removeEventListener('visibilitychange', look)
  })
</script>

{#if started}
  <div class={['proposal', { card: mini }]} role="group" aria-label="Started from this reply">
    <div class="row wrap">
      <span class="grow"><span class="dim">Started ·</span> {work ? workLabel(work)
        : started.number ? `${started.label} #${started.number}` : launchKinds[proposal.kind].label}</span>
      {#if work?.subagents}<span class="small">{subagentCount(work.subagents)}</span>{/if}
      {#if mini && status}<RunStatus {status} embedded/>{/if}
      <button class="link" onclick={() => ws.openThread(started.conversation_id, started.id)}>{started.kind === 'sprint' ? 'Go to sprint' : 'View'}</button>
      {#if mini && active(status) && !disabled}
        <Cancel run={{ id: started.id, progress: started.stopping ? 'Stopping…' : '' }}/>
      {/if}
    </div>
    {#if mini}
      <ul class="seats small">
        {#each started.seats ?? [] as { role, ...lead } (role)}<li><RoleCode code={role}/> {describeLead(lead)}</li>{/each}
      </ul>
      {#if proposal.notes?.length}<p class="small dim">{proposal.notes.join(' ')}</p>{/if}
      {#if active(status) || pullRequests.byRun[started.id]?.state === 'open'}<MergeQuestion/>{/if}
    {/if}
  </div>
{:else if waits}
  <div class="proposal card row" role="group" aria-label="Proposed launch">
    <span class="what grow"><b>{launchKinds[proposal.kind].label}</b> <span class="dim">· {cardLine(proposal)}</span></span>
    <Button size="sm" {disabled} onclick={open}><Play size={13}/> Open</Button>
  </div>
{/if}

<style>
  .proposal { font-size: 13px; overflow-wrap: anywhere }
  .card { border: 1px solid var(--line); background: var(--well); border-radius: 10px; padding: 8px 8px 8px 12px }
  .proposal.row, .row { gap: 6px 12px }
  .seats { list-style: none; margin: 6px 0 4px; padding: 0; display: grid; gap: 2px; color: var(--soft) }
  .what { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }
  b { font-weight: 580 }
  @media (max-width: 600px) { .what { white-space: normal } }
</style>
