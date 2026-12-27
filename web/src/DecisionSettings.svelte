<script lang="ts">
  import KeyLink from './KeyLink.svelte'
  import { api, ApiError, message, type KeyPage } from './api'
  import { Button, Card, Checkbox, SectionLabel, Status } from './lib/ui'

  // Settings → Server: whether Jev scores the decisions shells submit. Owner only.
  /** Opens the Vault add form for TypeSafe. */
  let { addKey }: { addKey?: () => void } = $props()
  type Setting = { jev: boolean; key: 'present' | 'missing' | 'rejected'; key_page: KeyPage | null }
  let data = $state<Setting>()
  let saving = $state(false)
  let error = $state('')

  async function save(jev: boolean) {
    saving = true
    error = ''
    try {
      data = await api<Setting>('/server/decisions', { jev })
    } catch (e) {
      error = e instanceof ApiError && e.status < 500 ? message(e) : 'Couldn’t save. Try again.'
      if (data) data = { ...data, jev: !jev }
    } finally { saving = false }
  }
  $effect(() => {
    const controller = new AbortController()
    api<Setting>('/server/decisions', undefined, controller.signal).then(result => data = result)
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })
</script>

<Card as="section" pad aria-label="Decisions" class="decision-settings">
  <SectionLabel as="h2">Decisions</SectionLabel>
  {#if data}
    <Checkbox bind:checked={data.jev} disabled={saving} onchange={e => save(e.currentTarget.checked)}>Use Jev for decisions and preferences</Checkbox>
    <p class="dim small">TypeSafe receives the proposed text, relevant chat context, current items in the same scope and feedback. The research model combines related items.</p>
    {#if data.jev && data.key !== 'present'}
      <div class="row wrap">
        <Status state="warning" label={data.key === 'missing' ? 'No key' : 'Key refused'} written/>
        {#if addKey && data.key === 'missing'}<Button size="sm" onclick={addKey}>Add key</Button>{/if}
        {#if data.key_page}<KeyLink page={data.key_page}>{data.key === 'missing' ? 'Get a key' : 'New key'} at {data.key_page.at}</KeyLink>{/if}
      </div>
    {/if}
  {/if}
  {#if error}<p class="line" role="alert"><Status state="failed" label={error} written/></p>{/if}
</Card>

<style>
  :global(.decision-settings) { margin-bottom: var(--section-gap); font-size: 13px; display: grid; gap: 10px }
</style>
