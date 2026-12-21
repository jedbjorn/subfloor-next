<script lang="ts">
  import { api } from './api'
  import { fileSize } from './output'
  import { workspace as ws } from './workspace.svelte'
  import DiskUsage, { type Storage } from './DiskUsage.svelte'
  import { Button, Card } from './lib/ui'
  let reading = $state.raw(api<Storage>('/outputs/usage'))
</script>

<Card as="section" pad class="output-storage" aria-label="Output storage">
  <div class="row wrap">
    <h2>Output storage</h2>
    <Button onclick={() => reading = api<Storage>('/outputs/usage')}>Refresh storage</Button>
    {#if ws.data?.can_maintain && !ws.stale}
      <DiskUsage update={usage => reading = Promise.resolve(usage)}/>
    {/if}
  </div>
  {#await reading}
    <p class="dim" role="status">Reading storage…</p>
  {:then usage}
    <div class="meters">
      {#each [{ title: 'All outputs', used: usage.bytes, max: usage.limit },
          { title: 'Kept outputs', used: usage.kept_bytes, max: usage.kept_limit }] as row}
        <label>
          <span class="row wrap">
            <strong class="grow">{row.title}</strong>
            <span class="dim" title={row.used.toLocaleString() + ' bytes'}>{fileSize(row.used)} of {fileSize(row.max)}</span>
          </span>
          <meter min="0" max={row.max} value={row.used}>{fileSize(row.used)}</meter>
        </label>
      {/each}
    </div>
    <p class="dim small">Server totals cover all users. Kept files count toward both limits.
    </p>
  {:catch}
    <p role="alert">Couldn’t read storage. Refresh to try again.</p>
  {/await}
</Card>

<style>
  .meters { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(100%,290px),1fr)); gap: 12px 32px }
  meter { display: block; width: 100%; margin-top: 5px }
  :global(.output-storage) { margin-top: 12px }
  h2 { margin-right: auto }
  @media (max-width: 600px) {
    h2 { flex-basis: 100% }
  }
</style>
