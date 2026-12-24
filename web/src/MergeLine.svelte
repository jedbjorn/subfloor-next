<script lang="ts">
  import { Status } from './lib/ui'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import type { DeliveryRound } from './api'
  import { stands, type PullWatch } from './prWatch'
  import { grantedBy, mergedLine, waitLine, yourMerge, type Line, type MergeView } from './merge'
  import MergeAction from './MergeAction.svelte'
  import MergeQuestion from './MergeQuestion.svelte'
  import { workspace as ws } from './workspace.svelte'

  // One line per piece of work: branch, PR, dev check, CI, review round and
  // who said to merge; then what the merge waits on, or what happened.
  let { runId, watch, branch, url, round, rounds, onchange }: {
    runId: string; watch: PullWatch; branch: string; url: string
    round?: DeliveryRound; rounds?: number; onchange: (merge: MergeView) => void
  } = $props()
  let merge = $derived(watch.merge)
  let by = $derived(merge && grantedBy(merge))
  let wait = $derived(merge && watch.state === 'open' ? waitLine(merge) : undefined)
  let after = $derived(merge && mergedLine(merge))
  // Only a sprint or a mini-sprint merges by itself once this is answered.
  let run = $derived(ws.runs.find(r => r.id === runId))
  let asks = $derived(yourMerge(watch) && (run?.kind === 'sprint' || !!run?.delivery?.agreed))
  let dev = $derived<Line | undefined>(round ? (round.check === 'passed' ? { state: 'done', label: 'Dev check' }
    : round.check === 'failed' ? { state: 'failed', label: 'Dev check' } : { state: 'waiting', label: 'Dev check' }) : undefined)
  let ci = $derived<Line>(watch.state !== 'open' && watch.checks.state !== 'green' ? { label: 'CI' }
    : watch.checks.state === 'green' ? { state: 'done', label: 'CI' }
    : watch.checks.state === 'red' ? { state: 'failed', label: 'CI' }
    : watch.checks.state === 'none' ? { label: 'No CI' } : { state: 'working', label: 'CI' })
</script>

{#snippet part(item: Line)}
  {#if item.state}<Status state={item.state} label={item.label} size="dense" written/>{:else}<span>{item.label}</span>{/if}
{/snippet}

<div class="merge" aria-label="Merge">
  <p class="row wrap facts">
    <a href={url} target="_blank" rel="noopener noreferrer">PR #{watch.number}<ExternalLink size={13}/></a>
    {#if watch.state === 'open'}<span class="dim">· {stands(watch)} · </span>{:else}<span class="dim">· </span>{/if}<code>{branch}</code>
    {#if dev}<span class="sep">·</span>{@render part(dev)}{/if}
    <span class="sep">·</span>{@render part(ci)}
    {#if rounds}<span class="sep">·</span><span>REV round {rounds}</span>{/if}
    {#if by}<span class="sep">·</span><span>Merge: {by}</span>{/if}
  </p>
  {#if after}
    <p class="row wrap" role="status">
      {#each after.parts as item, i}{#if i}<span class="sep">·</span>{/if}{@render part(item)}{/each}
    </p>
    {#if after.note}<p class="dim small">{after.note}</p>{/if}
  {:else if wait}
    <p class="row wrap" role="status">{@render part(wait)}</p>
  {/if}
  {#if asks}<MergeQuestion/>{/if}
  {#if watch.state === 'open'}
    <div class="row wrap"><MergeAction {runId} {watch} {onchange}/></div>
  {/if}
</div>

<style>
  .merge { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px }
  p.row { gap: 6px; align-items: center; margin: 0 }
  .sep { color: var(--dim) }
  code { color: var(--ink); font-size: 12px }
  a { display: inline-flex; align-items: center; gap: 4px; color: var(--ink); font-weight: 600 }
</style>
