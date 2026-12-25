<script lang="ts">
  import Download from '@lucide/svelte/icons/download'
  import { api, message, type Output } from './api'
  import { fileDate, fileSize } from './output'
  import { workspace as ws } from './workspace.svelte'
  import { attention } from './attention.svelte'
  import { Button } from './lib/ui'

  // The evidence files of one feature: what they are, when they go, and
  // the one action that saves them. `open` unfolds it once they have a date, and
  // it stays so to say where they were moved.
  let { project, feature, open = false }: { project: string; feature: string; open?: boolean } = $props()
  // Runs name their files alike, so each row says when its run was.
  type View = { files: (Output & { ran_at: string })[]; deletes_at: string | null; folder?: string }
  type Moved = { moved: unknown[]; failed: { id: string; name: string; error: string }[] }
  let view = $state.raw<View>()
  let busy = $state(false)
  let error = $state('')
  let failed = $state.raw<Moved['failed']>([])
  let round = $state(0)
  let path = $derived(`/projects/${project}/features/${feature}/evidence`)
  let here = $derived(view?.files.filter(f => !f.moved_to) ?? [])

  $effect(() => {
    ws.receivedAt
    round
    const controller = new AbortController()
    api<View>(path, undefined, controller.signal)
      .then(result => { view = result })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  async function move() {
    if (busy) return
    busy = true
    error = ''
    failed = []
    try {
      failed = (await api<Moved>(path + '/move', {})).failed
    } catch (e) { error = message(e) }
    finally {
      busy = false
      round++
      // Check in and the signs drop their reminder now, not at the next read.
      attention.refresh(true)
    }
  }
</script>

{#if view?.files.length}
  <details class="evidence" open={open && (!!view.deletes_at || here.length < view.files.length)}>
    <summary>
      Evidence · {view.files.length} {view.files.length === 1 ? 'file' : 'files'} ·
      {#if view.deletes_at}<span class="warn">deleted on {fileDate(view.deletes_at)}</span>
      {:else if here.length}<span class="dim">kept while the work goes on</span>
      {:else}<span class="dim">moved</span>{/if}
    </summary>
    {#if here.length}
      <p class="dim small">
        {#if !view.deletes_at}Deleted 7 days after the work is done.
        {:else if view.folder}Downloading does not stop the deletion. Move all saves them to {view.folder}.
        {:else}Downloading does not stop the deletion. Download what you want to keep.{/if}
      </p>
    {/if}
    <ul>
      {#each view.files as file (file.id)}
        <li class="row">
          <div class="grow">
            {#if file.moved_to}
              <span>{file.name}</span>
              <p class="dim small">{fileDate(file.ran_at)} · Moved to {file.moved_to}</p>
            {:else}
              <a href={ws.outputLink(file.id)} data-output={file.id}>{file.name}</a>
              <p class="dim small">{fileDate(file.ran_at)} · {fileSize(file.size)}</p>
            {/if}
          </div>
          {#if !file.moved_to}
            <a class="icon" href={file.url} download={file.name} title="Download" aria-label={'Download ' + file.name}><Download size={16}/></a>
          {/if}
        </li>
      {/each}
    </ul>
    {#each failed as file (file.id)}<p class="alert" role="alert">{file.name}: {file.error}</p>{/each}
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if view.folder && here.length}
      <div class="actions"><Button variant="primary" disabled={busy || ws.stale} onclick={move}>{busy ? 'Moving…' : 'Move all'}</Button></div>
    {/if}
  </details>
{/if}

<style>
  .evidence { font-size: 13px; overflow-wrap: anywhere }
  summary { cursor: pointer; font-weight: 500 }
  p { margin-top: 4px }
  ul { list-style: none; margin: 8px 0; padding: 0; max-height: 40dvh; overflow-y: auto }
  li { gap: 10px; padding: 7px 0; border-top: 1px solid var(--line) }
  li a { text-decoration: none }
  li p { margin-top: 2px }
</style>
