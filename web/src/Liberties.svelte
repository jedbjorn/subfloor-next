<script lang="ts">
  import type { Liberty, LibertyReport } from './api'
  import { describeLead } from './models.svelte'
  import { Status, type StatusState } from './lib/ui'

  // The choices the team made without asking (YOLO) or after a missed question.
  let { report }: { report: LibertyReport } = $props()
  const marks: Record<Liberty['mark'], [StatusState, string]> = {
    confirmed: ['done', 'Confirmed in code'],
    not_found: ['warning', 'Not found in code'],
    undeclared: ['warning', 'Found, not declared'],
    host: ['done', 'Recorded by the host'],
    unchecked: ['stopped', 'Not checked'],
  }
</script>

<section class="liberties" aria-label="Liberties taken">
  <h4>Liberties taken</h4>
  {#if !report.checked && report.skipped}<p class="small dim">{report.skipped}</p>{/if}
  {#if !report.items.length}
    <p class="small">None. The team took no liberties beyond the request.</p>
  {:else}
    <ul>
      {#each report.items as item}
        {const [state, label] = $derived(marks[item.mark] ?? marks.unchecked)}
        <li>
          <Status {state} {label} size="dense"/>
          <div>
            <p>{item.what}{#if item.where}{' · '}<code>{item.where}</code>{/if}</p>
            {#if item.variance}<small>Variance: {item.variance}</small>{/if}
            {#if item.decision}<small class="dim">Leaned on: {item.decision}</small>{/if}
            <small class="dim">{label} · {item.by}{item.note ? ' · ' + item.note : item.why ? ' · ' + item.why : ''}</small>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
  {#if report.checked && report.checker}<p class="small dim">Checked by {describeLead(report.checker)}</p>{/if}
</section>

<style>
  .liberties { display: grid; gap: 6px }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px }
  li { display: grid; grid-template-columns: auto minmax(0,1fr); gap: 8px; align-items: start }
  p { overflow-wrap: anywhere }
  small { display: block; font-size: 12px; overflow-wrap: anywhere }
  code { font-size: 12px }
</style>
