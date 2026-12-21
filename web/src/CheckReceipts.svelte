<script lang="ts">
  import { Status } from './lib/ui'
  import { checkStates } from './statusMap'
  import type { CheckReceipt } from './api'
  import { duration } from './timing'

  let { checks }: { checks?: CheckReceipt[] } = $props()
  const labels = { passed: 'Passed', failed: 'Failed', skipped: 'Skipped', blocked: 'Blocked' }
  function elapsed(ms: number | null) {
    if (ms == null) return '—'
    return ms < 1000 ? ms + ' ms' : duration(ms / 1000)
  }
</script>

{#if checks?.length}
  <ol class="small" aria-label="Verification results">
    {#each checks as check}
      {const date = $derived(new Date(check.checked_ms))}
      <li>
        <bdi>{check.label}</bdi>
        <strong><Status state={checkStates[check.status]} label={labels[check.status]} size="dense"/></strong>
        <span>{elapsed(check.duration_ms)}</span>
        <time datetime={date.toISOString()}>{date.toLocaleString()}</time>
      </li>
    {/each}
  </ol>
{/if}

<style>
  ol {
    container-type: inline-size;
    list-style: none;
    padding: 2px 12px;
    background: var(--canvas);
    color: var(--dim);
    border-radius: 8px;
    font-variant-numeric: tabular-nums;
  }
  li { display: grid; grid-template-columns: minmax(0, 1fr) 18px 66px 164px; align-items: baseline; gap: 1px 12px; padding: 6px 0 }
  li + li { border-top: 1px solid var(--line) }
  bdi { color: var(--ink); font-weight: 500; overflow-wrap: anywhere; white-space: pre-wrap }
  strong { display: grid; justify-items: end; align-self: center }
  span, time { text-align: right }
  @container (max-width: 430px) {
    li { grid-template-columns: minmax(0, 1fr) auto; gap: 1px 8px }
    time { grid-row: 2; text-align: left }
  }
</style>
