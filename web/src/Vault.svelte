<script lang="ts">
  import HelpLink from './HelpLink.svelte'
  import { Button, Card, Dialog, Empty, Field, Picker, Status } from './lib/ui'
  import { combine, keyCheckStates } from './statusMap'
  import { onDestroy, onMount } from 'svelte'
  import Plus from '@lucide/svelte/icons/plus'
  import KeyRound from '@lucide/svelte/icons/key-round'
  import KeyLink from './KeyLink.svelte'
  import VaultPassword from './VaultPassword.svelte'
  import { api, message, type KeyPage } from './api'
  import { attention } from './attention.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { COPIED, copySecret } from './vaultPassword'

  type Kind = { kind: string; label: string; scope: 'global' | 'project' | 'both'; integrated: boolean; revealable: boolean; ai: boolean; key_page: KeyPage | null }
  type Entry = {
    id: string; name: string; kind: string; project_id: string | null; alias: string | null; base_url: string | null
    models: string[]; hint: string | null; note: string; expires_at: string | null; version: number; revision: number
    locked: boolean; integrated: boolean; revealable: boolean; previous_hint: string | null
    /** Days after each rotation to remind; `rotate_due` once that has passed. */
    rotate_days: number | null; rotate_due: boolean; test_key: boolean
    check_status: 'ok' | 'rejected' | 'unreachable' | 'unsupported' | null; checked_at: string | null
    key_page: KeyPage | null
    /** Its value lay readable on the disk before the password. */
    was_readable: boolean
  }
  type Listing = {
    state: 'empty' | 'ready' | 'locked'; message: string | null
    lock: 'missing' | 'not_private' | 'different_key' | 'password' | 'newer' | null
    /** The key file is locked with a password. The server owner alone is told. */
    protected?: boolean
    /** `manage`: may delete an entry or add their own endpoint from here. */
    local: boolean; manage: boolean; entries: Entry[]; kinds: Kind[]
  }

  /** Open the add form for this kind once the listing loads (Research → Add key),
   *  or Rotate for this entry (an exposure finding's Rotate). */
  let { project, add, rotate }: { project?: string; add?: string; rotate?: string } = $props()
  let rotated = ''
  let data = $state.raw<Listing>()
  let busy = $state(false)
  let error = $state('')
  let reminder = $state<{ id: string; hint: string }>()
  let revealed = $state<Record<string, string>>({})
  let testing = $state<Record<string, boolean>>({})
  let clock = $state(Date.now())
  const timers = new Map<string, ReturnType<typeof setTimeout>>()
  let dialog = $state<{ mode: 'add' } | { mode: 'rotate' | 'delete'; entry: Entry }>()
  /** Set, change, recover or start over. `add`: the first token waits behind it. */
  let securing = $state<{ mode: 'set' | 'change' | 'recover' | 'reset'; add?: string }>()
  let password = $state('')
  let openError = $state('')
  let form = $state({ kind: '', name: '', value: '', note: '', expires: '', alias: '', base_url: '', models: '', remind: '0' })
  let formError = $state('')
  let notice = $state('')
  let legacy = $state(false)
  // A member keeps keys here for their own runs; the rest is the owner's.
  let owner = $derived(!!ws.data?.is_owner)

  let kinds = $derived((data?.kinds ?? []).filter(k =>
    (project ? k.scope !== 'global' : k.scope !== 'project') && (k.kind !== 'openai-compatible' || data?.manage)))
  let reminded = $derived(attention.items.some(i => i.source === 'vault-unprotected'))
  let chosen = $derived(kinds.find(k => k.kind === form.kind))

  async function load() {
    try {
      data = await api<Listing>('/vault' + (project ? '?project=' + project : ''))
      if (!project && owner) legacy = (await api<{ found: boolean }>('/vault/import')).found
      error = ''
    } catch (e) { error = message(e) }
  }
  async function importKey() {
    busy = true
    error = ''
    try {
      notice = (await api<{ message: string }>('/vault/import', {})).message
      await load()
      attention.refresh(true)
    } catch (e) { error = message(e) } finally { busy = false }
  }
  const CHECKS = {
    ok: { text: 'Key works', status: 'ok' },
    rejected: { text: 'Rejected by provider', status: 'rejected' },
    unreachable: { text: 'Could not reach provider', status: 'unreachable' },
  } as const
  function check(entry: Entry) {
    return entry.check_status && entry.check_status !== 'unsupported' ? CHECKS[entry.check_status] : undefined
  }
  function ago(at: string | null) {
    if (!at) return ''
    const minutes = Math.floor((clock - Date.parse(at)) / 60_000)
    if (minutes < 1) return 'just now'
    if (minutes < 60) return minutes + ' min ago'
    if (minutes < 48 * 60) return Math.floor(minutes / 60) + ' h ago'
    return Math.floor(minutes / 1440) + ' days ago'
  }
  async function test(entry: Entry) {
    testing[entry.id] = true
    error = ''
    try {
      await api('/vault/entries/' + entry.id + '/test', {})
      clock = Date.now()
      await load()
      attention.refresh(true)
    } catch (e) { error = message(e) } finally { delete testing[entry.id] }
  }
  const REMIND = { 0: 'Never', 7: 'Every 7 days', 30: 'Every 30 days', 90: 'Every 90 days', 180: 'Every 180 days', 365: 'Every year' }
  function label(kind: string) { return data?.kinds.find(k => k.kind === kind)?.label ?? kind }
  function days(entry: Entry) {
    return entry.expires_at === null ? null : Math.ceil((Date.parse(entry.expires_at) - Date.now()) / 86_400_000)
  }
  function open(next: NonNullable<typeof dialog>) {
    const first = kinds[0]?.kind ?? ''
    form = { kind: first, name: '', value: '', note: '', expires: '', alias: '', base_url: '', models: '',
      remind: String(next.mode === 'rotate' ? next.entry.rotate_days ?? 0 : 0) }
    formError = ''
    dialog = next
  }
  function close() { if (!busy) { form.value = ''; dialog = undefined } }
  async function run(work: () => Promise<void>) {
    busy = true
    formError = ''
    try {
      await work()
      form.value = ''
      dialog = undefined
      await load()
      attention.refresh(true)
    } catch (e) { formError = message(e) } finally { busy = false }
  }
  function submit(e: SubmitEvent) {
    e.preventDefault()
    const current = dialog
    if (!current) return
    if (current.mode === 'add') return run(async () => {
      const models = form.models.split(',').map(m => m.trim()).filter(Boolean)
      await api('/vault/entries', {
        name: form.name.trim() || chosen?.label, kind: form.kind, project_id: project ?? null, value: form.value,
        note: form.note, expires_at: form.expires || null, rotate_days: Number(form.remind), models,
        ...(form.kind === 'openai-compatible' ? { alias: form.alias, base_url: form.base_url } : {}),
      })
    })
    if (current.mode === 'rotate') return run(async () => {
      const entry = current.entry
      const result = await api<{ previous_hint: string | null }>('/vault/entries/' + entry.id + '/rotate', {
        value: form.value, version: entry.version, rotate_days: Number(form.remind),
      })
      hide(entry.id)
      reminder = entry.integrated && result.previous_hint ? { id: entry.id, hint: result.previous_hint } : undefined
    })
    if (current.mode === 'delete') return run(async () => {
      await api('/vault/entries/' + current.entry.id + '/delete', { version: current.entry.version })
      hide(current.entry.id)
    })
  }
  /** The first token of a new vault: the password comes before it. */
  function addToken(kind?: string) {
    if (data?.state === 'empty' && owner) securing = { mode: 'set', add: kind ?? '' }
    else addForm(kind)
  }
  function addForm(kind?: string) {
    securing = undefined
    open({ mode: 'add' })
    if (kind) form.kind = kind
  }
  async function secured(kept: string | null, keptReadable: boolean) {
    const was = securing
    securing = undefined
    password = ''
    notice = was?.mode === 'reset'
      ? 'New vault key started.' + (kept ? ' The previous key file was kept as ' + kept + ' beside it.' : '')
        + (keptReadable ? ' The kept file is readable without a password. Replace the keys it could open.' : '')
      : was?.mode === 'set' ? 'Password set.' : 'Password changed. Only the new recovery code works from now on.'
    await load()
    attention.refresh(true)
    if (was?.add !== undefined) addForm(was.add)
  }
  async function unlock(e: SubmitEvent) {
    e.preventDefault()
    busy = true
    openError = ''
    try {
      await api('/vault/open', { password })
      password = ''
      await load()
      attention.refresh(true)
    } catch (e) { openError = message(e) } finally { busy = false }
  }
  async function without() {
    busy = true
    error = ''
    try {
      await api('/vault/without', {})
      attention.refresh(true)
    } catch (e) { error = message(e) } finally { busy = false }
  }
  async function value(entry: Entry) {
    return (await api<{ value: string }>('/vault/entries/' + entry.id + '/reveal', {})).value
  }
  function hide(id: string) {
    clearTimeout(timers.get(id))
    timers.delete(id)
    delete revealed[id]
  }
  async function markTestKey(entry: Entry) {
    error = ''
    try {
      await api('/vault/entries/' + entry.id + '/test-key', {
        revision: entry.revision, test_key: !entry.test_key,
      })
      await load()
    } catch (e) { error = message(e) }
  }
  async function reveal(entry: Entry) {
    if (revealed[entry.id] !== undefined) return hide(entry.id)
    error = ''
    try {
      revealed[entry.id] = await value(entry)
      timers.set(entry.id, setTimeout(() => hide(entry.id), 30_000))
    } catch (e) { error = message(e) }
  }
  async function copy(entry: Entry) {
    error = ''
    try {
      await copySecret(revealed[entry.id] ?? await value(entry))
      notice = COPIED
    } catch (e) { error = message(e) }
  }
  const tick = setInterval(() => { clock = Date.now() }, 30_000)
  onMount(async () => {
    await load()
    if (add && data && data.state !== 'locked' && kinds.some(k => k.kind === add)) addToken(add)
  })
  $effect(() => {
    const entry = rotate && rotate !== rotated ? data?.entries.find(e => e.id === rotate) : undefined
    if (entry && data?.state !== 'locked') {
      rotated = entry.id
      open({ mode: 'rotate', entry })
    }
  })
  onDestroy(() => { clearInterval(tick); for (const id of timers.keys()) hide(id) })
</script>

{#snippet remind()}
  <Field label="Remind me to rotate it">
    <Picker bind:value={form.remind}>
      {#each Object.entries(REMIND) as [days, text]}<option value={days}>{text}</option>{/each}
      {#if !(form.remind in REMIND)}<option value={form.remind}>Every {form.remind} days</option>{/if}
    </Picker>
  </Field>
{/snippet}

<div class="row wrap heading">
  <h2 class="row grow"><KeyRound size={18} class="accent"/> {project ? 'Project tokens' : 'Token vault'}</h2>
  {#if data && data.state !== 'locked'}
    {#if data.protected && !project}<Button onclick={() => securing = { mode: 'change' }} disabled={busy}>Change password</Button>{/if}
    <Button onclick={() => addToken()} disabled={busy}><Plus size={14}/>Add token</Button>
  {/if}
</div>
{#if error}<p role="alert" class="alert">{error}</p>{/if}
{#if notice}<p role="status" class="page-note">{notice}</p>{/if}
{#if data}
  <p class="page-note">
    {#if owner}{project ? 'This project only. Replaces a global key of the same kind.' : 'Available to every project.'} Integrated keys are write-only.
    {:else}{project ? 'Your runs in this project only. Replaces your global key of the same kind.' : 'Your runs only, in every project. Keys are write-only.'}{/if}
  </p>
  {#if data.lock === 'password' && owner}
    <Card as="section" pad class="vault" aria-label="Vault closed">
      <form class="fields" onsubmit={unlock}>
        <h3>Vault closed</h3>
        <p>Open the vault to resume work that needs its keys. <HelpLink page="workspace" section="the-vaults-password" label="How work resumes after a restart"/></p>
        <!-- Password managers want a name beside the password. -->
        <input type="text" name="username" autocomplete="username" value="Subfloor vault" readonly class="name"/>
        <Field label="Password"><input bind:value={password} type="password" name="password" required autocomplete="current-password" spellcheck="false"/></Field>
        {#if openError}<p role="alert" class="alert">{openError}</p>{/if}
        <div class="actions">
          {#if data.local && !project}<Button type="button" variant="danger" disabled={busy} onclick={() => securing = { mode: 'reset' }}>Reset vault key</Button>{/if}
          <Button type="button" disabled={busy} onclick={() => securing = { mode: 'recover' }}>Use recovery code</Button>
          <Button type="submit" variant="primary" disabled={busy || !password}>{busy ? 'Opening…' : 'Open'}</Button>
        </div>
      </form>
    </Card>
  {:else if data.state === 'locked'}
    <Card as="section" pad class="vault" aria-label="Vault locked">
      <p class="warn">{data.message}</p>
      {#if data.local && !project && (data.lock === 'missing' || data.lock === 'different_key')}
        <div class="actions"><Button variant="danger" onclick={() => securing = { mode: 'reset' }}>Reset vault key</Button></div>
      {/if}
    </Card>
  {:else if data.state === 'ready' && data.protected === false && !project}
    <Card as="section" pad class="vault" aria-label="Protect your keys">
      <div class="row wrap">
        <p class="warn grow">Your keys can be read from this computer's disk.</p>
        {#if reminded}<Button onclick={without} disabled={busy}>Go without</Button>{/if}
        <Button variant="primary" onclick={() => securing = { mode: 'set' }} disabled={busy}>Set a password</Button>
      </div>
    </Card>
  {/if}
  {#if legacy && !project}
    <Card as="section" pad class="vault" aria-label="Plaintext OpenCode key">
      <div class="row wrap">
        <p class="warn grow">Plaintext OpenCode key found. Import it into the vault; the file is deleted afterwards.</p>
        {#if data.local}
          <Button variant="primary" onclick={importKey} disabled={busy}>Import</Button>
        {:else}
          <small>Import it on the server.</small>
        {/if}
      </div>
    </Card>
  {/if}
  {#if data.entries.length}
    <Card as="section" class="vault" aria-label="Tokens">
      {#each data.entries as entry (entry.id)}
        {const left = $derived(days(entry))}
        {const checked = $derived(check(entry))}
        <article class="row wrap" aria-label={entry.name}>
          <div class="grow">
            <h3>{entry.name}</h3>
            <p>{label(entry.kind)}{entry.alias ? ' · ' + entry.alias : ''} · {entry.integrated ? 'Integrated' : 'Stash'}{entry.hint ? ' · ••' + entry.hint : ''}</p>
            {#if entry.test_key}<small>Available to your agents for box commands</small>{/if}
            {#if entry.note}<small>{entry.note}</small>{/if}
            {#if entry.was_readable && !entry.locked}<small class="warn">Replace to be sure: an old copy of the disk can still hold it.</small>{/if}
            {#if revealed[entry.id] !== undefined}<code class="secret" aria-label="Revealed value">{revealed[entry.id]}</code>{/if}
            {#if reminder?.id === entry.id}<small class="warn" role="status">Old key ••{reminder.hint}: delete it at {#if entry.key_page}<KeyLink page={entry.key_page} inline>the provider</KeyLink>{:else}the provider{/if}.</small>{/if}
          </div>
          <div class="row wrap">
            {const status = $derived(combine(
              entry.locked && data.state === 'ready' && ['you', 'Needs a value'],
              checked && !entry.locked && [keyCheckStates[checked.status], checked.text, ago(entry.checked_at)],
              left !== null && left <= 0 ? ['blocked', 'Expired']
                : left !== null && left < 14 && ['warning', 'Expires in ' + left + (left === 1 ? ' day' : ' days')],
              entry.rotate_due && ['warning', 'Time to rotate']))}
            {#if checked && !entry.locked}
              <span role="status" aria-label={'Check ' + entry.name} class="state">{#if status}<Status {...status}/>{/if}</span>
            {:else if status}
              <Status {...status}/>
            {/if}
            {#if entry.kind !== 'custom' && !entry.locked && data.state === 'ready'}
              <Button size="sm" aria-label={'Test ' + entry.name} onclick={() => test(entry)} disabled={busy || testing[entry.id]}>{testing[entry.id] ? 'Testing…' : 'Test'}</Button>
            {/if}
            {#if data.state === 'ready' && !entry.locked}
              <Button size="sm" onclick={() => markTestKey(entry)} disabled={busy}>{entry.test_key ? 'Unmark test key' : 'Mark as test key'}</Button>
            {/if}
            {#if data.state !== 'locked'}
              <Button size="sm" aria-label={'Rotate ' + entry.name} onclick={() => open({ mode: 'rotate', entry })} disabled={busy}>Rotate</Button>
            {/if}
            {#if entry.revealable && data.local && !entry.locked}
              <Button size="sm" aria-label={(revealed[entry.id] !== undefined ? 'Hide ' : 'Reveal ') + entry.name} onclick={() => reveal(entry)}>{revealed[entry.id] !== undefined ? 'Hide' : 'Reveal'}</Button>
              <Button size="sm" aria-label={'Copy ' + entry.name} onclick={() => copy(entry)}>Copy</Button>
            {/if}
            {#if data.manage}
              <Button variant="danger" size="sm" aria-label={'Delete ' + entry.name} onclick={() => open({ mode: 'delete', entry })} disabled={busy}>Delete</Button>
            {/if}
          </div>
        </article>
      {/each}
    </Card>
  {:else if data.state !== 'locked'}
    <Card as="section" class="vault">
      <Empty>
        {#if owner}
          <p>Add a key to get started. <HelpLink page="workspace" section="token-vault" label="Which keys you can reveal"/></p>
        {:else}
          <p>{project ? 'Add a key here to use another one in this project.' : 'Add an AI provider key for OpenCode, or a search key for research.'}</p>
        {/if}
      </Empty>
    </Card>
  {/if}
{/if}

{#if securing}
  {const first = $derived(securing.add)}
  <VaultPassword mode={securing.mode} later={first === undefined ? undefined : () => addForm(first)}
    close={() => securing = undefined} done={secured}/>
{/if}
{#if dialog}
  <Dialog title={dialog.mode === 'add' ? 'Add token' : (dialog.mode === 'rotate' ? 'Rotate ' : 'Delete ') + dialog.entry.name} {close}>
    <form class="fields" onsubmit={submit}>
      {#if dialog.mode === 'add'}
        <Field label="Kind">
          <Picker bind:value={form.kind} data-focus>
            {#each kinds as kind}<option value={kind.kind}>{kind.label}</option>{/each}
          </Picker>
        </Field>
        <Field label="Name"><input bind:value={form.name} maxlength="80" placeholder={chosen?.label}/></Field>
        {#if form.kind === 'openai-compatible'}
          <div class="pair">
            <Field label="Provider id"><input bind:value={form.alias} required placeholder="my-llm"/></Field>
            <Field label="Base URL"><input bind:value={form.base_url} required type="url" placeholder="https://…/v1"/></Field>
          </div>
        {/if}
        <div class="key">
          <Field label="Value"><input bind:value={form.value} type="password" required autocomplete="new-password" spellcheck="false"/></Field>
          {#if chosen?.key_page}<KeyLink page={chosen.key_page}>Get a key at {chosen.key_page.at}</KeyLink>{/if}
        </div>
        {#if chosen?.ai && !project}
          <Field label="Models"><input bind:value={form.models} placeholder="Optional, comma separated"/></Field>
        {/if}
        <div class="pair">
          <Field label="Note"><input bind:value={form.note} maxlength="2000"/></Field>
          <Field label="Expires"><input bind:value={form.expires} type="date"/></Field>
        </div>
        {@render remind()}
      {:else if dialog.mode === 'rotate'}
        <div class="key">
          <Field label="New value">
            <input bind:value={form.value} type="password" required autocomplete="new-password" spellcheck="false" data-focus/>
          </Field>
          {#if dialog.entry.key_page}<KeyLink page={dialog.entry.key_page}>New key at {dialog.entry.key_page.at}</KeyLink>{/if}
        </div>
        {@render remind()}
      {:else}
        <p>Delete <strong>{dialog.entry.name}</strong>? The stored value is gone for good.</p>
      {/if}
      {#if formError}<p role="alert" class="alert">{formError}</p>{/if}
      <div class="actions">
        <Button type="button" disabled={busy} onclick={close}>Cancel</Button>
        <Button type="submit" variant={dialog.mode === 'delete' ? 'danger' : 'primary'}
          disabled={busy}>
          {dialog.mode === 'add' ? 'Save token' : dialog.mode === 'rotate' ? 'Rotate' : 'Delete'}
        </Button>
      </div>
    </form>
  </Dialog>
{/if}

<style>
  .heading { margin-bottom: 8px }
  :global(.surface.vault) { padding: var(--panel-padding); margin-bottom: var(--section-gap); overflow-wrap: anywhere }
  article { gap: var(--section-gap) }
  article + article { margin-top: 16px; padding-top: 16px; border-top: 1px solid var(--line) }
  h2.row { flex-basis: max-content }
  p { font-size: 13px }
  h3 + p, small { display: block; color: var(--dim); margin-top: 4px }
  :global(.empty) p + p { margin-top: 6px }
  .secret { display: block; margin-top: 8px; font-size: 12px; color: var(--accent); white-space: pre-wrap; word-break: break-all }
  .state { display: inline-flex }
  .name { display: none }
  .key { display: grid; gap: 6px; justify-items: start }
  .key > :global(.field) { width: 100% }
  @media (max-width: 630px) { article > .grow { flex-basis: max-content } }
</style>
