<script lang="ts">
  import { Card, Status as StatusMark } from './lib/ui'
  import RefreshCw from '@lucide/svelte/icons/refresh-cw'
  import Terminal from '@lucide/svelte/icons/terminal'
  import Dialog from './Dialog.svelte'
  import HelpLink from './HelpLink.svelte'
  import { api, ApiError, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { Button } from './lib/ui'

  const names = { codex: 'Codex', claude: 'Claude Code' }
  type Installation = {
    provider: keyof typeof names; revision: string; allowed: boolean; eligible: boolean
    startup: boolean; automatic: boolean; blocked: boolean; reason: string | null
    state: 'idle' | 'requested' | 'running' | 'checked' | 'changed' | 'unchanged' | 'cancelled' | 'failed' | 'unknown'
    action: 'check' | 'update' | null; version: string | null; previous: string | null
    at: string | null; detail: string | null
  }
  type Status = { busy: boolean; paused: boolean; providers: Installation[] }
  let data = $state.raw<Status>()
  let confirming = $state.raw<Installation>()
  let posting = $state(false)
  let reading = $state(false)
  let reload = $state(0)
  let error = $state('')
  let readError = $state('')
  let running = $derived(data?.providers.some(p => p.state === 'running'))
  let stale = $derived(confirming && data?.providers.find(p => p.provider === confirming?.provider)?.revision !== confirming.revision)

  function outcome(item: Installation) {
    const action = item.action === 'check' ? 'Check' : item.automatic ? 'Startup update' : 'Update'
    switch (item.state) {
      case 'idle': return ''
      case 'requested': return action + ' requested · Waiting for idle'
      case 'running': return action + ' running'
      case 'checked': return 'Version checked'
      case 'changed': return item.automatic ? 'Version changed on startup' : 'Version changed'
      case 'unchanged': return item.automatic ? 'Version unchanged on startup' : 'Version unchanged'
      case 'cancelled': return action + ' cancelled'
      case 'failed': return action + ' failed'
      case 'unknown': return action + ' outcome unknown'
    }
  }

  // Follow private workspace events without repeating any account or model probes.
  $effect(() => {
    ws.receivedAt
    reload
    if (posting) return
    const controller = new AbortController()
    reading = true
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(15000)])
    api<Status>('/harness-updates', undefined, signal).then(result => {
      if (controller.signal.aborted) return
      readError = ''
      data = result
    }).catch(e => {
      if (controller.signal.aborted) return
      data = confirming = undefined
      readError = message(e)
    }).finally(() => { if (!controller.signal.aborted) reading = false })
    return () => controller.abort()
  })

  async function submit(item: Installation, action: 'check' | 'update' | 'cancel') {
    if (posting || stale || (running && action !== 'cancel')) return
    confirming = undefined
    posting = true
    error = ''
    try {
      data = await api<Status>('/harness-updates', {
        provider: item.provider, revision: item.revision, action,
      }, AbortSignal.timeout(15000))
    } catch (e) {
      data = undefined
      error = e instanceof ApiError && e.status < 500 ? message(e)
        : 'Couldn’t confirm the request. Review the current status before trying again.'
    } finally { posting = false }
  }
</script>

<Card as="section" pad class="cli-updates" aria-label="CLI updates">
  <div class="row wrap">
    <h2 class="grow row"><Terminal size={18} class="accent"/> CLI updates</h2>
    <Button disabled={posting || reading} onclick={() => { error = ''; reload++ }}>
      <RefreshCw size={14} class={reading ? 'spin' : ''}/> Reload status
    </Button>
  </div>
  <p class="dim">Checks and updates run when the server is idle.
    <HelpLink page="models" section="update-a-shared-cli" label="How CLI updates work"/></p>
  {#if error || readError}<p class="alert" role="alert">{error || readError}</p>{/if}
  {#if data}
    {#if data.paused}
      <p class="warn" role="status">Paused for maintenance. Requests will wait.</p>
    {:else if data.busy}
      <p class="warn" role="status">Server busy. New requests will wait.</p>
    {/if}
    {#each data.providers as item (item.provider)}
      {const disabled = $derived(posting || running || !item.allowed || !item.eligible)}
      <div class="provider row wrap" role="group" aria-label={names[item.provider] + ' CLI'}>
        <div class="grow">
          <div class="row wrap">
            <h3>{names[item.provider]}</h3>
            <span class="dim small">{item.version ? 'Last observed ' + item.version : 'Version unknown'}</span>
            {#if item.allowed && !item.startup}<span class="dim small">Startup updates off</span>{/if}
          </div>
          {#if item.at}
            <p role="status" class="row wrap">
              <strong><StatusMark label={outcome(item)} written live={false}
                state={item.state === 'failed' ? 'failed' : item.state === 'unknown' ? 'warning' : item.state === 'running' ? 'working'
                  : item.state === 'requested' ? 'waiting' : 'done'}/></strong>
              {#if item.previous && item.previous !== item.version && ['changed', 'checked', 'failed', 'unknown'].includes(item.state)}
                <span class="dim small">Previously {item.previous}</span>
              {/if}
              <time class="dim small" datetime={item.at}>{timestamp(item.at, true)}</time>
            </p>
          {/if}
          {#if item.detail}<p>{item.detail}</p>{/if}
          {#if item.blocked && item.state !== 'running'}
            <p class="warn">Assignments suspended until a version check passes.</p>
          {/if}
          {#if !item.allowed}
            <p class="dim">Updates are off on this server.</p>
          {:else if !item.eligible}
            <p class="dim">Check the native Linux launcher’s path and permissions.</p>
          {:else if item.reason}
            <p class="dim">{item.reason}</p>
          {/if}
          {#if item.startup}<p class="accent">A successful check or update enables updates on restart.</p>{/if}
        </div>
        {#if item.state === 'requested'}
          <Button disabled={posting} onclick={() => submit(item, 'cancel')}>Cancel request</Button>
        {:else}
          <div class="row wrap">
            <Button {disabled} onclick={() => submit(item, 'check')}>Check version</Button>
            <Button disabled={disabled || item.blocked} onclick={() => confirming = item}>Update when idle</Button>
          </div>
        {/if}
      </div>
    {/each}
  {:else if !readError}
    <p class="dim" role="status">Reading update status…</p>
  {/if}
</Card>

{#if confirming}
  <Dialog title={'Update ' + names[confirming.provider] + '?'} close={() => confirming = undefined}>
    <div class="fields">
      {#if stale}
        <p class="warn" role="alert">This installation or request changed. Close and review its status.</p>
      {:else if running}
        <p class="warn" role="status">Wait for the current CLI check or update to finish.</p>
      {:else}
        <p>Affects <strong>every project on this server</strong>. Stop other clients using this CLI. Runs when idle.</p>
      {/if}
      <div class="actions">
        <Button data-focus onclick={() => confirming = undefined}>Cancel</Button>
        <Button variant="primary" disabled={stale || running || posting} onclick={() => submit(confirming!, 'update')}>Confirm update</Button>
      </div>
    </div>
  </Dialog>
{/if}

<style>
  :global(.cli-updates) { margin-top: var(--section-gap); font-size: 13px }
  h2 { flex-basis: max-content }
  .provider { border-top: 1px solid var(--line); padding-top: 12px }
  .provider > .grow { flex-basis: 290px }
  .provider p { margin-top: 4px }
</style>
