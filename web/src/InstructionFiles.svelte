<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text'
  import { api, message } from './api'
  import { hasDraft, startDraft } from './drafts'
  import { listed, loadFiles } from './projectRules'
  import { workspace as ws } from './workspace.svelte'

  // `bring`: the ADM chat this stands in, which takes it up itself.
  let { bring }: { bring?: () => void } = $props()

  // The project's own instruction files, until an admin had them gone through once. No agent reads
  // them any more, and nothing in them is lost without a word.
  let files = $state.raw<string[]>([])
  let busy = $state(false)
  let error = $state('')
  let id = $derived(ws.project!.id)
  let admin = $derived(ws.project!.role === 'admin')
  $effect(() => {
    files = []
    if (!admin) return
    const controller = new AbortController()
    loadFiles(id, controller.signal).then(found => files = found.files).catch(() => {})
    return () => controller.abort()
  })
  async function skip() {
    busy = true
    error = ''
    try {
      await api('/projects/' + id + '/instruction-files/sorted', {})
      files = []
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

{#if files.length}
  <p class="files" role="status">
    <span class="what" title={files.length > 1 ? 'The files stay as they are' : 'The file stays as it is'}><FileText size={14}/> Agents no longer read {listed(files)}.</span>
    <button class="link" title="ADM puts what still holds where every agent finds it" onclick={bring ?? (() => startDraft('ADM', 'read-instructions'))}>{!bring && hasDraft('ADM') ? 'Open ADM draft' : 'Bring over what matters'}</button>
    <button class="link" disabled={busy} onclick={skip}>Not needed</button>
  </p>
  {#if error}<p class="alert" role="alert">{error}</p>{/if}
{/if}

<style>
  .files { display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 0 14px; margin: 0; font-size: 12.5px; color: var(--dim); overflow-wrap: anywhere }
  .what { display: inline-flex; align-items: center; gap: 7px; min-height: 28px }
  .what :global(svg) { flex: none }
  .link { min-height: 28px }
  .files + :global(.page-note) { margin-top: 16px }
</style>
