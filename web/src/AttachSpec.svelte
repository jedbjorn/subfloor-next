<script lang="ts">
  import { api, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Picker } from './lib/ui'

  // An opened redline goes to a spec, so that whoever works from the spec gets it. It is deleted with that work.
  let { id, spec }: { id: string; spec?: string } = $props()
  let error = $state('')
  let busy = $state(false)
  let open = $derived(new Set(ws.plan.features.filter(f => f.status !== 'shipped' && f.status !== 'retired').map(f => f.id)))
  let specs = $derived(ws.plan.docs.filter(d => d.kind === 'spec' && !d.frozen && !d.retired && d.feature_id && open.has(d.feature_id)))
  let chosen = $derived(specs.find(d => d.id === spec))

  async function attach(select: HTMLSelectElement) {
    busy = true
    error = ''
    try {
      await api('/files/' + id + '/spec', { spec_id: select.value })
      await ws.refresh()
    } catch (e) {
      error = message(e)
      select.value = spec ?? ''
    } finally { busy = false }
  }
</script>

<span class="attach">
  {#if error}<small role="alert">{error}</small>{/if}
  <Picker label="Attach to spec" value={chosen?.id ?? ''} disabled={busy || !specs.length}
    selected={chosen ? 'Spec #' + chosen.number + ' · ' + chosen.title : specs.length ? 'Attach to spec' : 'No open spec'}
    onchange={e => void attach(e.currentTarget)}>
    <option value="" disabled hidden>Attach to spec</option>
    {#each specs as doc (doc.id)}<option value={doc.id}>#{doc.number} · {doc.title}</option>{/each}
  </Picker>
</span>

<style>
  /* In the lightbox, which is dark in both themes. */
  .attach { display: flex; flex: 0 1 260px; align-items: center; gap: 8px; min-width: 150px }
  .attach :global(select) { background: transparent; border-color: rgba(255, 255, 255, .25) }
  .attach :global(option) { color: #ebebf0; background: #1a1a1f }
  .attach :global(.picker svg) { color: #c1c1cc }
  small { color: #ff8790 }
</style>
