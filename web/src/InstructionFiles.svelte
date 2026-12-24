<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text'
  import { api, message } from './api'
  import { hasDraft, startDraft } from './drafts'
  import { listed, loadRules } from './projectRules'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  // The project's own instruction files, until an admin had them gone through once. No agent reads
  // them any more, and nothing in them is lost without a word.
  let files = $state.raw<string[]>([])
  let busy = $state(false)
  let error = $state('')
  let project = $derived(ws.project!)
  $effect(() => {
    ws.receivedAt
    if (project.role !== 'admin') { files = []; return }
    const controller = new AbortController()
    loadRules(project.id, controller.signal).then(found => files = found.files).catch(() => {})
    return () => controller.abort()
  })
  async function skip() {
    busy = true
    error = ''
    try {
      await api('/projects/' + project.id + '/instruction-files/sorted', {})
      files = []
    } catch (e) {
      error = message(e)
    } finally { busy = false }
  }
</script>

{#if files.length}
  <div class="files" role="status">
    <p><FileText size={15}/> <span>Agents no longer read {listed(files)}. {files.length > 1 ? 'The files stay' : 'The file stays'} as {files.length > 1 ? 'they are' : 'it is'}.</span></p>
    <div class="row wrap">
      <Button size="sm" onclick={() => startDraft('ADM', 'read-instructions')}>{hasDraft('ADM') ? 'Open ADM draft' : 'Bring over what matters with ADM'}</Button>
      <button class="link" disabled={busy} onclick={skip}>Not needed</button>
    </div>
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
  </div>
{/if}

<style>
  .files { display: grid; gap: 8px; margin-bottom: var(--section-gap); padding: 10px 14px; text-align: left; font-size: 13px; color: var(--soft); background: var(--canvas); border: 1px solid var(--line); border-radius: 8px; overflow-wrap: anywhere }
  p { display: flex; gap: 8px; margin: 0 }
  p :global(svg) { flex: none; margin-top: 2px }
  .row { gap: 14px }
</style>
