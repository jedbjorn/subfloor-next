<script lang="ts">
  import { api, ApiError, message, type CommandMode } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Card, SectionLabel, Segmented, Status } from './lib/ui'
  import { commandHints, commandModes } from './commands'

  // Global settings: the server default for command access. Projects follow it
  // unless they choose their own in Settings → General.
  let mode = $derived<CommandMode>(ws.data?.commands_default ?? 'approve')
  let saving = $state(false)
  let error = $state('')

  async function choose(next: CommandMode) {
    saving = true
    error = ''
    try {
      await api('/server/commands', { mode: next })
      await ws.refresh()
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save. Try again.'
    } finally { saving = false }
  }
</script>

<Card as="section" pad aria-label="Commands" class="panel commands-default">
  <SectionLabel as="h2">Commands</SectionLabel>
  <Segmented label="Commands" fill value={mode} disabled={saving} onchange={choose} options={commandModes}/>
  <p class="small dim">{commandHints[mode]} Projects use this unless they choose.</p>
  {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
</Card>

<style>
  :global(.commands-default) { display: grid; gap: 10px; align-content: start }
  :global(.commands-default .segments button) { flex: 1 1 0; justify-content: center }
</style>
