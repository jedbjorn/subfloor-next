<script lang="ts">
  import Package from '@lucide/svelte/icons/package'
  import ExternalLink from '@lucide/svelte/icons/external-link'
  import { api, message, timestamp } from './api'
  import { workspace as ws } from './workspace.svelte'
  import { allow, releaseStates, type Release, type Releases } from './releases'
  import ReleaseActions from './ReleaseActions.svelte'
  import ReleaseAudit from './ReleaseAudit.svelte'
  import { Button, Card, Checkbox, Status } from './lib/ui'

  let data = $state<Pick<Releases, 'releases' | 'github' | 'can_edit' | 'audits'>>()
  let settings = $state<Pick<Releases, 'steps' | 'file' | 'deploys' | 'key' | 'can_edit'>>()
  let showSettings = $state(false)
  let settingsError = $state('')
  let error = $state('')
  let busy = $state(false)
  let open = $state<string>()
  let log = $state<string>()
  const path = '/projects/' + ws.project!.id + '/releases'
  let steps = $derived(settings?.steps?.plan)

  $effect(() => {
    ws.here('releases', 'github', 'settings')
    if (ws.stale) return
    const controller = new AbortController()
    api<Releases>(path + '?part=list', undefined, controller.signal).then(found => {
      if (!controller.signal.aborted) { data = found; error = '' }
    })
      .catch(e => { if (!controller.signal.aborted) error = message(e) })
    return () => controller.abort()
  })

  $effect(() => {
    ws.here('releases', 'github', 'settings', 'attention')
    if (!showSettings || ws.stale) { settings = undefined; return }
    settingsError = ''
    const controller = new AbortController()
    api<Releases>(path + '?part=settings', undefined, controller.signal).then(found => {
      if (!controller.signal.aborted) settings = found
    }).catch(e => { if (!controller.signal.aborted) settingsError = message(e) })
    return () => controller.abort()
  })

  // The log of the release that is open, again while it runs.
  const active = (status?: Release['status']) => status === 'running' || status === 'waiting'
  $effect(() => {
    const id = open
    if (!id || ws.stale) { log = undefined; return }
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    let previous: { tag: string; status: Release['status'] } | undefined
    let reading = false
    let changed = false
    let completed = false
    async function read() {
      reading = true
      changed = false
      try {
        const query = previous ? '?' + new URLSearchParams(previous) : ''
        const found = await api<{ status: Release['status']; tag: string; log?: string }>(
          '/releases/' + id + '/log' + query, undefined, controller.signal)
        if (controller.signal.aborted) return
        previous = { tag: found.tag, status: found.status }
        if (found.log !== undefined) log = found.log
        completed = !active(found.status)
        if (!completed || changed) timer = setTimeout(read, completed ? 0 : 2000)
      } catch (e) { if (!controller.signal.aborted) error = message(e) }
      finally { reading = false }
    }
    // A held release can start again. A published one can log its cleanup.
    releaseChanged = () => {
      if (controller.signal.aborted) return
      if (reading) changed = true
      else if (completed) {
        clearTimeout(timer)
        void read()
      }
    }
    void read()
    return () => { controller.abort(); clearTimeout(timer) }
  })
  let releaseChanged: (() => void) | undefined
  $effect(() => {
    if (ws.here('releases')) releaseChanged?.()
  })

  async function run(work: () => Promise<unknown>) {
    if (busy) return
    busy = true
    error = ''
    try { await work() }
    catch (e) { error = message(e) }
    finally { busy = false }
  }
  const deploys = (on: boolean) => run(async () => { settings = await api<Releases>(path + '?part=settings', { deploys: on }) })
  const audit = () => run(async () => {
    const audits = await api<Releases['audits']>('/projects/' + ws.project!.id + '/audits', {})
    data = { ...data!, audits }
  })
  let byHand = $derived(data?.audits.list.find(a => !a.release))
  const permit = (id: string, key: string) => run(async () => { await allow(id, key); await ws.refresh() })
</script>

<div class="panels page-columns" style:--columns="minmax(0, 2fr) minmax(0, 1fr)">
  <Card as="section" pad aria-label="Releases">
    <div class="row wrap">
      <h2 class="row grow"><Package size={18} class="accent"/> Releases</h2>
      {#if data?.can_edit && data.github}
        <Button size="sm" disabled={busy || ws.stale || !data.audits.ready} onclick={audit}
          title="Look for leaks in everything this repository shows since the last audit">Audit now</Button>
      {/if}
    </div>
    {#if error}<p class="alert" role="alert">{error}</p>{/if}
    {#if data}
      {#if byHand}<article class="release"><ReleaseAudit audit={byHand}/></article>{/if}
      {#each data.releases as release (release.id)}
        <article class="release">
          <p class="row wrap">
            <Status state={releaseStates[release.status]} size="dense" decorative/>
            <strong>{release.version}</strong>
            <span class="grow">{release.line}</span>
            <span class="dim small">{timestamp(new Date(release.at).toISOString())}</span>
          </p>
          {#each release.findings as finding}
            <p class="row wrap small">
              <code>{finding.place}</code>
              <span>{finding.kind ?? (finding.name ? `the vault value “${finding.name}”` : 'a vault value')}</span>
              {#if release.can.allow && finding.key}
                <Button size="sm" disabled={busy || ws.stale} onclick={() => permit(release.id, finding.key!)}>Allow</Button>
              {/if}
            </p>
          {/each}
          <p class="row wrap small">
            {#if release.url}<a href={release.url} target="_blank" rel="noopener noreferrer">Open on GitHub<ExternalLink size={13}/></a>{/if}
            <button class="link" aria-expanded={open === release.id}
              onclick={() => { log = undefined; open = open === release.id ? undefined : release.id }}>Log</button>
            <ReleaseActions {release}/>
          </p>
          {#if open === release.id}<pre class="log">{log ?? 'Reading…'}</pre>{/if}
          {const audited = $derived(data.audits.list.find(a => a.release === release.id))}
          {#if audited}<ReleaseAudit audit={audited}/>{/if}
        </article>
      {:else}
        <p class="dim">{data.github ? 'None yet. Ask DEV or PLN for a release.' : 'Connect this project to GitHub first.'}</p>
      {/each}
    {:else if !error}<p role="status">Reading releases…</p>{/if}
  </Card>
  {#if data}
    <Card as="section" pad aria-label="How a release is made">
      <details ontoggle={e => showSettings = e.currentTarget.open}>
        <summary>How it is made</summary>
        {#if settingsError}<p class="alert" role="alert">{settingsError}</p>
        {:else if showSettings && !settings}<p class="dim small" role="status">Reading release settings…</p>
        {:else if settings}
        {#if steps}
          <ol class="small">
            {#each steps.build as step}<li>{step.name}</li>{/each}
            {#each steps.test as step}<li>{step.name}{step.on === 'test box' ? ' · on a test box' : ''}</li>{/each}
            <li>Live drive: REV installs and uses it</li>
            <li>Check for secrets, sign and publish</li>
          </ol>
          <p class="dim small">From <code>{settings.file}</code>.</p>
        {:else}
          <p class="dim small">{settings.steps?.problem ?? 'Not set up. DEV writes it with the first release.'}</p>
        {/if}
        <Checkbox checked={settings.deploys} disabled={busy || ws.stale || !settings.can_edit}
          onchange={e => deploys(e.currentTarget.checked)}>Publishing deploys to a server</Checkbox>
        <p class="dim small">{settings.deploys ? 'A finished release waits for a project admin to publish it.' : 'A finished release is published by itself after REV’s go.'}</p>
        {#if settings.key}
          <h3>Signing key</h3>
          <p class="small"><code>{settings.key.fingerprint}</code></p>
          <p class="dim small">This server keeps the key and never shows it. The public half is in every release:</p>
          <pre class="key">{settings.key.line}</pre>
        {/if}
        {/if}
      </details>
    </Card>
  {/if}
</div>

<style>
  .panels > :global(.record) { font-size: 13px; color: var(--soft) }
  .panels > :global(.record + .record) { margin-top: 0 }
  h2, h3 { color: var(--ink) }
  .release { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; padding: 10px 0; border-top: 1px solid var(--line) }
  .release > p { margin: 0; gap: 6px 10px; overflow-wrap: anywhere }
  .release strong { color: var(--ink) }
  .release > p a { display: inline-flex; align-items: center; gap: 4px; color: var(--ink) }
  ol { margin: 0; padding-left: 18px }
  code { color: var(--ink); overflow-wrap: anywhere }
  pre { margin: 0; font-size: 12px; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--ink) }
  .log { max-height: 320px; overflow: auto; padding: 8px; border: 1px solid var(--line) }
  .key { user-select: all }
</style>
