<script lang="ts">
  import { api, ApiError, message, type Mode } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Card, Checkbox, SectionLabel, Segmented, Status } from './lib/ui'
  import SourceLine from './SourceLine.svelte'
  import { modeNames } from './team'

  // Global settings → Defaults, for the server owner: whether work opens a
  // draft PR before review, and the team a new project starts with.
  let defaults = $derived(ws.data!.server_defaults)
  let busy = $state(false)
  let error = $state('')
  const modes = (['solo', 'small', 'large'] as const).map(value => ({ value, label: modeNames[value] }))

  async function set(change: { draft_prs?: boolean | null; team?: Mode | null }) {
    busy = true
    error = ''
    try {
      await api('/server/defaults', change)
      await ws.refresh()
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save. Try again.'
    } finally { busy = false }
  }
</script>

<Card as="section" pad aria-label="Server defaults" class="panel server-defaults">
  <SectionLabel as="h2">For everyone</SectionLabel>
  <div class="row wrap">
    <Checkbox class="grow" checked={defaults.draft_prs} disabled={busy || ws.stale}
      onchange={e => set({ draft_prs: e.currentTarget.checked })}>Open a draft PR before review</Checkbox>
    <SourceLine source={defaults.sources.draft_prs} disabled={busy || ws.stale}
      reset={defaults.sources.draft_prs === 'global' ? () => set({ draft_prs: null }) : undefined}/>
  </div>
  <div class="row wrap">
    <h3 class="grow">Team for new projects</h3>
    <SourceLine source={defaults.sources.team} disabled={busy || ws.stale}
      reset={defaults.sources.team === 'global' ? () => set({ team: null }) : undefined}/>
  </div>
  <Segmented label="Team for new projects" fill value={defaults.team} disabled={busy || ws.stale}
    onchange={(team: Mode) => set({ team })} options={modes}/>
  <p class="small dim">Existing projects keep their team.</p>
  {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
</Card>

<style>
  :global(.server-defaults) { display: grid; gap: 10px; align-content: start; grid-template-columns: minmax(0, 1fr) }
  :global(.server-defaults .segments button) { flex: 1 1 0; justify-content: center }
  h3 { font-size: 13px; font-weight: 500 }
</style>
