<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import KeyLink from './KeyLink.svelte'
  import { api, ApiError, message, type KeyPage } from './api'
  import { Button, Card, Checkbox, Field, SectionLabel, Slider, Status } from './lib/ui'

  // Settings → Server: whether Jev works on what people record, and how many entries each list holds. Owner only.
  /** Opens the Vault add form for TypeSafe. */
  let { addKey }: { addKey?: () => void } = $props()
  type Setting = { jev: boolean; limit: number; key: 'present' | 'missing' | 'rejected'; key_page: KeyPage | null }
  let data = $state<Setting>()
  let saving = $state(false)
  let error = $state('')

  // What the server holds, so a refused change goes back to it.
  let saved: Setting | undefined
  async function save(change: { jev: boolean } | { limit: number }) {
    saving = true
    error = ''
    try {
      data = saved = await api<Setting>('/server/decisions', change)
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save. Try again.'
      if (saved) data = { ...saved }
    } finally { saving = false }
  }
  $effect(() => {
    const controller = new AbortController()
    api<Setting>('/server/decisions', undefined, controller.signal).then(result => data = saved = result)
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
</script>

<Card as="section" pad aria-label="Decisions" class="decision-settings">
  <SectionLabel as="h2">Decisions</SectionLabel>
  {#if data}
    <Checkbox bind:checked={data.jev} disabled={saving} onchange={e => save({ jev: e.currentTarget.checked })}>Use Jev for decisions and preferences</Checkbox>
    <p class="dim small">Jev tidies decisions and preferences in the background. <HelpLink page="workspace" section="jev-and-typesafe" label="How Jev works"/></p>
    {#if data.jev && data.key !== 'present'}
      <div class="row wrap">
        <Status state="warning" label={data.key === 'missing' ? 'No key' : 'Key refused'} written/>
        {#if addKey && data.key === 'missing'}<Button size="sm" onclick={addKey}>Add key</Button>{/if}
        {#if data.key_page}<KeyLink page={data.key_page}>{data.key === 'missing' ? 'Get a key' : 'New key'} at {data.key_page.at}</KeyLink>{/if}
      </div>
    {/if}
    <HelpLink page="workspace" section="the-limit" label="How the entry limit works"/>
    <Field label="Entries in each list" for="entry-limit"
      hint="A lower limit applies the next time the list is processed.">
      <Slider id="entry-limit" label="Entries in each list" min={5} max={50} bind:value={data.limit} disabled={saving}
        onchange={limit => save({ limit })}/>
    </Field>
  {/if}
  {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
</Card>

<style>
  :global(.decision-settings) { margin-bottom: var(--section-gap); font-size: 13px; display: grid; gap: 10px }
</style>
