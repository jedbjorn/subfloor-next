<script lang="ts">
  import { api, ApiError, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Card, Field, SectionLabel, Slider, Status } from './lib/ui'

  // Settings → Server: the usage reserve and the room for published files.
  type Limits = { files_gb: number; kept_gb: number; reserve: number }
  let data = $state<Limits>()
  let saving = $state(false)
  let error = $state('')

  async function read(signal?: AbortSignal) {
    try {
      data = await api<Limits>('/server/limits', undefined, signal)
    } catch (e) { if (!signal?.aborted) error = message(e) }
  }
  async function save(change: Partial<Limits>) {
    saving = true
    error = ''
    try {
      data = await api<Limits>('/server/limits', change)
      await ws.refresh()
    } catch (e) {
      const text = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save. Try again.'
      await read()
      error = text
    } finally { saving = false }
  }
  $effect(() => {
    const controller = new AbortController()
    void read(controller.signal)
    return () => controller.abort()
  })
</script>

<Card as="section" pad aria-label="Usage reserve" class="server-limits">
  <SectionLabel as="h2">Usage reserve</SectionLabel>
  {#if data}
    <Field label="Hold new work at" for="usage-reserve"
      hint={`Past ${data.reserve}% of a plan’s usage, work moves to your fallback or waits. You can let a turn go over.`}>
      <Slider id="usage-reserve" label="Hold new work at" min={50} max={100} step={5} bind:value={data.reserve}
        format={n => n + '%'} disabled={saving} onchange={reserve => save({ reserve })}/>
    </Field>
  {/if}
</Card>
<Card as="section" pad aria-label="Chat files" class="server-limits">
  <SectionLabel as="h2">Chat files</SectionLabel>
  {#if data}
    <div class="row wrap sizes">
      <Field label="All files, GB">
        <input class="control" type="number" min="1" max="1000" step="1" value={data.files_gb} disabled={saving}
          onchange={e => save({ files_gb: Math.round(e.currentTarget.valueAsNumber) })}/>
      </Field>
      <Field label="Kept files, GB">
        <input class="control" type="number" min="1" max={data.files_gb} step="1" value={data.kept_gb} disabled={saving}
          onchange={e => save({ kept_gb: Math.round(e.currentTarget.valueAsNumber) })}/>
      </Field>
    </div>
    <p class="dim small">Images and videos last 72 hours, documents and decks 7 days, unless kept.</p>
  {/if}
</Card>
{#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}

<style>
  :global(.server-limits) { margin-bottom: var(--section-gap); font-size: 13px; display: grid; gap: 10px }
  .sizes { gap: 12px; align-items: flex-end }
  .sizes input { width: 120px }
</style>
