<script lang="ts">
  import Dialog from './Dialog.svelte'
  import { api, message, timestamp, type Output } from './api'
  import { fileDate, fileSize, retention } from './output'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  let { file, viewer = false }: { file: Output; viewer?: boolean } = $props()
  let busy = $state(false)
  let error = $state('')
  let confirmation = $state.raw<Output>()
  // Null for evidence of work that still goes on.
  let date = $derived(file.kept_at ?? file.expires_at)

  function choose() {
    error = ''
    if (file.kept_at && file.deadline_passed) confirmation = file
    else void change(file)
  }
  function cancel() {
    if (!busy) confirmation = undefined
  }
  async function change(original: Output, permanent = false) {
    if (busy) return
    busy = true
    error = ''
    try {
      await api('/outputs/' + original.id + '/keep', original.kept_at
        ? { keep: false, kept_at: original.kept_at, confirm_expired: permanent || undefined }
        : { keep: true }, AbortSignal.timeout(15000))
    } catch (e) {
      error = message(e)
    } finally {
      // A stale release or crossed deadline must be decided again on a fresh reading.
      await ws.refresh()
      confirmation = undefined
      busy = false
    }
  }
</script>

<div class={['retention', { viewer }]}>
  <div class="grow">
    <div class="row wrap">
      {#if viewer}<span title={file.size.toLocaleString() + ' bytes'}>{fileSize(file.size)}</span>{/if}
      {#if date}
        <time datetime={date} title={timestamp(date, true)} aria-live="polite">
          {file.evidence ? retention(file) : (file.kept_at ? 'Kept ' : 'Expires ') + fileDate(date)}
        </time>
      {:else}<span aria-live="polite">{retention(file)}</span>{/if}
    </div>
    {#if file.kind === 'markdown' && viewer && !file.evidence}<p>Keep linked files separately.</p>{/if}
    {#if file.kept_at && viewer && !file.deadline_passed}<p>Release restores expiry on {fileDate(file.expires_at!)}.</p>{/if}
    {#if file.drive_round}
      <p>Live drive · Round {file.drive_round}</p>
    {/if}
    {#if !file.can_keep && !file.evidence}
      <p>Keep after the run ends.</p>
    {/if}
  </div>
  {#if file.can_keep}
    <Button class="keep" disabled={busy || ws.stale} onclick={choose}
      title={!file.kept_at ? 'Keep this file privately' : file.deadline_passed ? 'Release removes this file permanently' :
        'Return to normal expiry on ' + timestamp(file.expires_at!, true)}>
      {busy ? 'Saving…' : file.kept_at ? 'Release' : 'Keep'}
    </Button>
  {/if}
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
</div>

{#if confirmation}
  {const original = $derived(confirmation)}
  <Dialog title="Release kept file?" close={cancel}>
    <div class="fields">
      <div>
        <h3>{original.name}</h3>
        <p class="dim small">Original expiry · {fileDate(original.expires_at!)}</p>
      </div>
      <p>Release deletes the file immediately and permanently. The run stays.</p>
      <div class="actions">
        <a class="link" href={original.url} download={original.name}>Download first</a>
        <Button onclick={cancel} data-focus disabled={busy}>Cancel</Button>
        <Button variant="danger" onclick={() => change(original, true)} disabled={busy || ws.stale}>Release permanently</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .retention { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; color: var(--dim); font-size: 12px }
  .retention .row { column-gap: 14px; row-gap: 0 }
  .viewer { flex: none; padding: 8px 18px; border-top: 1px solid var(--line); background: var(--bg) }
  /* Keep and Release swap in place: one width, so the row does not shift. */
  .retention :global(.keep), .actions :global(.btn) { min-width: 76px }
  .alert { flex-basis: 100% }
  .link { margin-right: auto }
  .fields { overflow-wrap: anywhere }
  @media (max-width: 600px) {
    .viewer { padding: 8px 12px max(8px,env(safe-area-inset-bottom)) }
  }
</style>
