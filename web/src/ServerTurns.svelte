<script lang="ts">
  import { api, ApiError, message } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Card, Field, Picker, SectionLabel, Status } from './lib/ui'

  // Settings → Server: how much work runs at once, and the owner's cap on turns.
  type Snapshot = {
    turns: number
    source: 'owner' | 'host' | 'test'
    auto: number
    choice: number | null
    choices: number[]
    checks: number
    jobs: number
    memory: { total_mb: number | null; available_mb: number | null; floor_mb: number; low: boolean }
    running: number
    queued: number
    held: number
    recent: { turns: number; stalled: number; went_on: number; cancelled: number; died: number }
  }
  let data = $state.raw<Snapshot>()
  let error = $state('')
  let saving = $state(false)

  async function read(signal?: AbortSignal) {
    try {
      data = await api<Snapshot>('/server/turns', undefined, signal)
      error = ''
    } catch (e) {
      if (!signal?.aborted) error = message(e)
    }
  }

  async function choose(value: string) {
    saving = true
    error = ''
    try {
      data = await api<Snapshot>('/server/turns', { turns: value === 'auto' ? null : Number(value) })
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save the cap. Try again.'
    } finally { saving = false }
  }

  $effect(() => {
    ws.anywhere('queue', 'server')
    const controller = new AbortController()
    void read(controller.signal)
    return () => controller.abort()
  })

  const gb = (mb: number) => (mb / 1024).toFixed(1) + ' GB'
  let caps = $derived(data ? [
    `Up to ${data.turns} ${data.turns === 1 ? 'turn' : 'turns'} at once`,
    `${data.checks} ${data.checks === 1 ? 'check' : 'checks'}`,
    `${data.jobs} ${data.jobs === 1 ? 'background job' : 'background jobs'}`,
  ].join(' · ') : '')
  let work = $derived(data ? `${data.running} running` + (data.queued ? ` · ${data.queued} waiting` : '') : '')
  let recent = $derived.by(() => {
    if (!data?.recent.turns) return ''
    const { turns, stalled, went_on, cancelled, died } = data.recent
    const how = [went_on && `${went_on} went on`, cancelled && `${cancelled} cancelled`].filter(Boolean).join(', ')
    return `Last 30 days: ${turns} ${turns === 1 ? 'turn' : 'turns'} · ${stalled} stalled${how ? ` (${how})` : ''} · ${died} died`
  })
</script>

<Card as="section" pad aria-label="Turns at once" class="server-turns">
  <SectionLabel as="h2">Turns at once</SectionLabel>
  {#if data}
    <p class="row wrap caps">
      <strong>{caps}</strong>
      <span class="dim small">{work}</span>
    </p>
    {#if data.memory.available_mb !== null}
      <p class="small memory">
        {#if data.memory.low}
          <Status state="warning" written label={'Low memory · ' + gb(data.memory.available_mb) + ' free. New work waits.'}/>
        {:else}
          <span class="dim">{gb(data.memory.available_mb)} free{data.memory.total_mb ? ' of ' + gb(data.memory.total_mb) : ''}</span>
        {/if}
      </p>
    {/if}
    {#if recent}<p class="dim small memory">{recent}</p>{/if}
    <Field label="Turn cap" hint="Each turn is one agent working. New work also waits while memory or the processor is short.">
      <Picker class="turn-cap" value={data.choice === null ? 'auto' : String(data.choice)} disabled={saving}
        onchange={event => choose(event.currentTarget.value)}>
        <option value="auto">Auto ({data.auto} on this computer)</option>
        {#each data.choices as n (n)}<option value={String(n)}>{n}</option>{/each}
      </Picker>
    </Field>
  {:else if !error}
    <p class="dim" role="status">Reading…</p>
  {/if}
  {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
</Card>

<style>
  :global(.server-turns) { margin-bottom: var(--section-gap); font-size: 13px; display: grid; gap: 10px }
  .caps { gap: 4px 12px }
  .memory { margin-top: -4px }
  :global(.server-turns .turn-cap) { max-width: 260px }
</style>
