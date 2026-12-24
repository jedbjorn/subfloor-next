<script lang="ts">
  import { Button, Card, Status } from './lib/ui'
  import { connectionStates, linkState } from './statusMap'
  import { onMount } from 'svelte'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Network from '@lucide/svelte/icons/network'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import Deferred from './Deferred.svelte'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import KeyLink from './KeyLink.svelte'
  import { api, message, type KeyPage, type OpenCodeProfile } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { attention } from './attention.svelte'

  let { openVault }: { openVault?: () => void } = $props()

  const states = {
    connected: 'Connected', disconnected: 'Signed out', missing: 'Not installed',
    unavailable: 'Unavailable', pending: 'Awaiting device approval', stopped: 'Stopped',
  }
  type State = keyof typeof states
  type Serve = {
    device: { state: State; host: string | null; login: string | null; tagged?: boolean; server?: boolean }
    /** `operators`: devices tagged tag:sf-operator are the owner. Owner `local` means no login. */
    access: { host: string | null; owner: string; port?: number; operators?: boolean }
    /** Devices the tailnet reports with tag:sf-operator, read live. */
    operators?: { name: string; online: boolean }[]
    managed: boolean
    binding: 'connected' | 'missing' | 'in_use' | 'unknown' | 'public'
    command: string
    /** Paired or proposed Serve port: 443 unless another app already uses it. */
    port: number | null
    address: string | null
  }
  type Accounts = { local: boolean; serve: Serve | null; codex: State; claude: State; claude_expires?: number | null; opencode?: OpenCodeProfile | null; key_pages: KeyPage[]; github: State | null }
  let accounts = $state.raw<Accounts>()
  let serve = $derived(accounts?.serve)
  let busy = $state(false)
  let error = $state('')
  let info = $state('')
  let confirming = $state(false)
  const services = {
    codex: { name: 'Codex', command: 'codex login' },
    claude: { name: 'Claude Code', command: 'claude auth login' },
    github: { name: 'GitHub', command: 'gh auth login --hostname github.com --web --skip-ssh-key' },
    tailscale: { name: 'Tailscale', command: 'tailscale up' },
  }

  async function load() {
    busy = true
    error = info = ''
    try {
      accounts = await api<Accounts>('/connections')
      attention.refresh(true)
      if (JSON.stringify(accounts.opencode) !== JSON.stringify(ws.data?.opencode)) await ws.refresh()
    }
    catch (e) { error = message(e) }
    finally { busy = false }
  }
  async function open(service: keyof typeof services) {
    busy = true
    error = info = ''
    try {
      await api('/connections/open', { service })
      info = 'Finish signing in to ' + services[service].name + ' here, then refresh.'
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  async function importKey() {
    busy = true
    error = info = ''
    try {
      const done = await api<{ message: string }>('/vault/import', {})
      await load()
      info = done.message
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  async function pair() {
    if (!serve || busy) return
    const enable = !serve.access.host
    busy = true
    error = info = ''
    try {
      await api('/connections/serve', { enable, host: serve.access.host || serve.device.host, login: serve.device.login ?? '', port: serve.port })
      confirming = false
      await Promise.all([load(), ws.refresh()])
    } catch (e) { error = message(e) }
    finally { busy = false }
  }
  onMount(() => { void load() })
</script>

{#snippet serviceRow(key: keyof typeof services, reported: State)}
  {const service = $derived(services[key])}
  {const left = $derived(key === 'claude' && reported === 'connected' && typeof accounts?.claude_expires === 'number' ? accounts.claude_expires - Date.now() / 1000 : null)}
  {const lapsed = $derived(left !== null && left <= 0)}
  {const status = $derived(reported)}
  {const soon = $derived(left !== null && left > 0 && left <= 7 * 86400)}
  {const days = $derived(left === null ? 0 : Math.max(1, Math.ceil(left / 86400)))}
  <article class="row wrap" aria-label={service.name}>
    <div class="grow">
      <h3>{service.name}</h3>
      {#if key === 'github'}<p>Server owner’s GitHub CLI.</p>{/if}
      {#if lapsed}<small>Sign-in was due to end — if Claude turns fail, sign in again.</small>{/if}
      {#if soon}<small class="warn">Sign-in ends in {days} {days === 1 ? 'day' : 'days'} — sign in again to keep unattended work running.</small>{/if}
      {#if status === 'missing'}
        <small>Install the CLI on the server and refresh.</small>
      {:else if accounts?.local && service.command && (['disconnected', 'stopped', 'unavailable'].includes(status) || soon || lapsed)}
        <code>{service.command}</code>
      {/if}
    </div>
    <div class="row wrap">
      <Status state={connectionStates[status]} label={states[status]}/>
      {#if accounts?.local && service.command && (['disconnected','stopped'].includes(status) || soon || lapsed)}
        <Button aria-label={'Sign in to ' + service.name} onclick={() => open(key)} disabled={busy}>
          <ExternalLink size={14}/>{status === 'stopped' ? 'Connect' : 'Sign in'}
        </Button>
      {/if}
    </div>
  </article>
{/snippet}

<div class="row wrap heading">
  <h2 class="grow">Accounts on {location.host}</h2>
  <Button onclick={load} disabled={busy}><RefreshCw size={14} class={busy ? 'spin' : ''}/>{busy ? 'Checking…' : 'Refresh'}</Button>
</div>
{#if error && !confirming}<p role="alert" class="alert">{error}</p>{/if}
{#if info}<p role="status" class="accent">{info}</p>{/if}
{#if accounts}
  <p class="page-note"><strong>{ws.data!.user}</strong> · Model accounts cover all your projects here.
    {#if !accounts.local}<HelpLink page="tailscale" section="connect-a-members-provider-account" label="How to connect your account"/>{/if}
  </p>
  <Card as="section" class="connection" aria-label="Accounts">
    {@render serviceRow('codex', accounts.codex)}
    {@render serviceRow('claude', accounts.claude)}
    {#if accounts.opencode}
      {const profile = $derived(accounts.opencode)}
      <article class="row wrap" aria-label="OpenCode">
        <div class="grow">
          <h3>OpenCode</h3>
          {#if profile.message}
            <p>{profile.message}</p>
          {:else}
            <p>
              {#if profile.providers?.length}Keys in Vault · {profile.providers.join(' · ')}{:else}No AI provider key in Vault.{/if}
            </p>
            {#if !profile.providers?.length && accounts.key_pages.length}
              <p class="row wrap dim">Get a key at {#each accounts.key_pages as page (page.url)}<KeyLink {page}>{page.at}</KeyLink>{/each}</p>
            {/if}
            {#if profile.models.length}
              <code>{profile.models.join(' · ')}</code>
            {:else if profile.providers?.length}
              <small>List model IDs on a key in Vault to choose them.</small>
            {/if}
            {#if profile.legacy}
              <small class="warn" role="status">Plaintext OpenCode key found{accounts.local ? '' : ' · Import it in Vault on the server'}.</small>
            {/if}
          {/if}
        </div>
        <div class="row wrap">
          <Status state={connectionStates[profile.status === 'configured' ? 'configured' : 'unavailable']}
            label={profile.status === 'configured' ? 'Configured' : 'Unavailable'}/>
          {#if profile.legacy && accounts.local}
            <Button onclick={importKey} disabled={busy}>Import</Button>
          {/if}
          {#if openVault && !profile.message}
            <Button onclick={openVault}>{profile.providers?.length ? 'Keys in Vault' : 'Add a key in Vault'}</Button>
          {/if}
        </div>
      </article>
    {/if}
    {#if accounts.github}{@render serviceRow('github', accounts.github)}{/if}
  </Card>
  {#if serve}
    <Card as="section" pad class="connection" aria-label="Tailscale access">
      <div class="row wrap">
        <h2 class="row grow"><Network size={18} class="accent"/> Remote access</h2>
        <HelpLink page="tailscale" section="pair-the-host-and-use-official-sign-in" label="How remote access works"/>
      </div>
      {@render serviceRow('tailscale', serve.device.state)}
      <div class="row wrap pairing">
        <div class="grow">
          <h3>Tailscale Serve</h3>
          {#if serve.access.host}
            {#if serve.access.owner !== 'local'}<p>Server owner · {serve.access.owner}</p>{/if}
            {#if serve.access.operators}<p>Owner access · devices tagged tag:sf-operator</p>{/if}
            <code>https://{serve.address ?? serve.access.host}/</code>
          {:else if serve.device.host && serve.device.login}
            <p>{serve.address ?? serve.device.host} · {serve.device.login}</p>
            <small>Pairing grants full server owner access.</small>
          {:else if serve.device.tagged}
            <p>Tagged server · run on it:</p>
            <code>./scripts/subfloor cli tailnet</code>
          {:else}
            <p>Pair an untagged host with a user login and full device name.</p>
          {/if}
        </div>
        {#if serve.managed}
          <span class="dim small">Configured by host</span>
        {:else if serve.access.host || (serve.device.host && serve.device.login)}
          <Button disabled={busy || (!serve.access.host && (serve.binding === 'public' || !serve.port))}
            onclick={() => { error = ''; confirming = true }}>{serve.access.host ? 'Disable access' : 'Pair Tailscale'}</Button>
        {/if}
      </div>
      {#if serve.access.operators || serve.device.server}
        <div class="operators" aria-label="Operator devices">
          <h3>Devices tagged tag:sf-operator</h3>
          {#if !serve.access.operators}<small>No access until <code>./scripts/subfloor cli tailnet --operators</code> turns it on.</small>{/if}
          {#each serve.operators ?? [] as device (device.name)}
            <p class="row"><span class="grow">{device.name}</span><Status state={linkState(device.online)} label={device.online ? 'Online' : 'Offline'}/></p>
          {:else}
            <small>None on the tailnet. Tag your laptop or desktop in Tailscale.</small>
          {/each}
        </div>
      {/if}
      {#if serve.binding === 'public'}
        <p class="warn">Disable public Funnel here before using private Serve.</p>
      {:else if serve.access.host}
        {#if serve.binding === 'connected'}
          <p><Status state="connected" label="Private Serve route connected." written/></p>
        {:else if serve.binding === 'missing'}
          <div class="setup">
            <h3>Finish connecting this server</h3>
            <p>Run on the server. Keep the local operator port private.</p>
            <code>{serve.command}</code>
          </div>
        {:else if serve.binding === 'in_use'}
          <p class="warn">Address in use. Review existing Serve routes first.</p>
        {:else}
          <p class="warn">Private route unconfirmed. Run <code>tailscale serve status</code>.</p>
        {/if}
      {/if}
    </Card>
  {:else}
    <Card as="section" pad class="connection">
      <h3>Tailscale · {ws.data!.user}</h3>
      <p>Sign in to Tailscale on this device. Ask the owner for a server profile.</p>
    </Card>
  {/if}
  <p class="small dim">Enter credentials only in the official tools.</p>
  {#if accounts.local}
    <Deferred label="CLI updates" inline load={() => import('./HarnessUpdates.svelte')}>
      {#snippet children(HarnessUpdates)}<HarnessUpdates/>{/snippet}
    </Deferred>
  {/if}
{/if}

{#if confirming && serve}
  <Dialog title={serve.access.host ? 'Disable remote access' : 'Pair Tailscale'} close={() => { if (!busy) confirming = false }}>
    <div class="fields">
      {#if serve.access.host}
        <p>Disable remote access for everyone? Local work continues. Serve routes stay in place.</p>
      {:else}
        <p>Grant <strong>{serve.device.login}</strong> full server owner access via <strong>{serve.address ?? serve.device.host}</strong>?</p>
        {#if serve.port && serve.port !== 443}<small>Port 443 is in use, so Subfloor uses port {serve.port}.</small>{/if}
      {/if}
      {#if error}<p role="alert" class="alert">{error}</p>{/if}
      <div class="actions">
        <Button disabled={busy} onclick={() => confirming = false}>Cancel</Button>
        <Button variant={serve.access.host ? 'danger' : 'primary'} disabled={busy} onclick={pair}>{serve.access.host ? 'Disable access' : 'Pair Tailscale'}</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  .heading { margin-bottom: 8px }
  :global(.surface.connection) { padding: var(--panel-padding); margin-bottom: var(--section-gap); overflow-wrap: anywhere }
  article, .pairing { gap: var(--section-gap) }
  article + article, .pairing { margin-top: 16px; padding-top: 16px; border-top: 1px solid var(--line) }
  h2, p { overflow-wrap: anywhere }
  h2.row { flex-basis: max-content }
  p { font-size: 13px }
  h3 + p, small { color: var(--dim); margin-top: 4px }
  .alert, [role=status] { margin-bottom: 14px }
  .operators { display: grid; gap: 4px; margin-top: 16px; padding-top: 16px; border-top: 1px solid var(--line) }
  .setup { display: grid; gap: 7px; color: var(--soft); padding: 14px; border-radius: 8px; background: var(--bg) }
  code { font-size: 12px; color: var(--accent) }
  @media (max-width: 630px) { article > .grow, .pairing > .grow { flex-basis: max-content } }
</style>
