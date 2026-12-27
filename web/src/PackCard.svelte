<script lang="ts">
  import { Button, Card, Status } from './lib/ui'
  import { packState } from './statusMap'
  import type { Snippet } from 'svelte'
  import { timestamp } from './api'
  import ComponentLines from './ComponentLines.svelte'
  import { workspace as ws } from './workspace.svelte'
  import { packStatus, platforms, supportsTest, toolStatus, sharedRunner, needsSharedRunner, runnerSetup, type Pack, type Environment } from './environments'

  let { target, pack, packs, now, busy, attempt, configure, test, check, children }: {
    target: Environment; pack: Pack; packs: Pack[]; now: number; busy: boolean
    attempt?: { error?: string }; configure: (change?: 'year' | 'update') => void
    test: () => void; check: () => void; children: Snippet
  } = $props()
  // Programs the host installs with this add-on, whether or not it is enabled.
  let lines = $derived((target.components ?? []).filter(line => line.pack === pack.id))
  let enabled = $derived(target.packs.includes(pack.id))
  let applicable = $derived(pack.platforms.includes(target.platform))
  let depends = $derived(packs.find(p => p.requires === pack.id && target.packs.includes(p.id)))
  let version = $derived(target.pack_versions[pack.id] ?? pack.version)
  let result = $derived(packStatus(target, target, pack.id, now))
  let receipt = $derived(result.test)
  let testing = $derived(attempt && !attempt.error)
  let canPrepare = $derived(needsSharedRunner(target) || (sharedRunner(target) && !target.observation?.runner))
  let canTest = $derived(!target.paused && version === pack.version && (canPrepare ||
    (target.has_runner && result.state !== 'unsupported' && (!target.observation || supportsTest(target, pack)))))
</script>

<Card as="article" class="pack" aria-label={pack.name}>
  <div class="row wrap">
    <h2>{pack.name}</h2>
    <span class="grow dim small">v{version}</span>
    {#if enabled}<span class="small"><Status state="done" label="Enabled" written/></span>{/if}
  </div>
  <p>{pack.summary}</p>
  {#if lines.length}<ComponentLines {lines} owner={ws.data!.is_owner} {busy} checked={check}/>{/if}
  {#if enabled}
    {#if pack.id === 'revit'}
      <div class="row wrap small">
        <strong class="grow">Revit · {target.revit_year || 'Newest installed'}</strong>
        <button class="link" disabled={busy} onclick={() => configure('year')}>Change year</button>
      </div>
    {/if}
    <div class="status small" role="status">
      {#if testing}
        <strong><Status state="working" label={'Testing on ' + target.name + '…'} written/></strong>
      {:else if attempt?.error}
        <strong><Status state="warning" label="Test unconfirmed" written/></strong>
        <span>{attempt.error}</span>
      {:else}
        <strong><Status state={packState(result)} written
          label={result.state === 'available' && !canTest ? 'Setup test unavailable' : result.label}/></strong>
        {#if needsSharedRunner(target)}
          <span>{runnerSetup(target)}</span>
        {:else if canPrepare && target.observation}
          <span>{target.observation.detail}</span>
        {:else if !target.has_runner}
          <span>Ask the server owner to pair the runner.</span>
        {:else if result.state !== 'available' || !canTest}
          <span>{result.detail}</span>
        {/if}
        {#if result.state === 'passed' && receipt?.observed}<span>{receipt.observed}</span>{/if}
      {/if}
      {#if receipt}
        <details>
          <summary>Last test · {receipt.status} · <time datetime={receipt.checked_at}>{timestamp(receipt.checked_at, true)}</time></summary>
          <div>Pack v{receipt.version} · Runner {receipt.runner_version || 'version unknown'} · Connection revision {receipt.machine_revision}</div>
          {#if receipt.detail !== result.detail || attempt}<div>{receipt.detail}</div>{/if}
          {#if receipt.observed && (result.state !== 'passed' || attempt)}<div>{receipt.observed}</div>{/if}
        </details>
      {/if}
    </div>
    {#if depends}<span class="small dim">Required by {depends.name}</span>{/if}
  {/if}
  <div class="row wrap bottom">
    {#if enabled}
      {#if version !== pack.version}
        <Button disabled={busy} onclick={() => configure('update')}>Review v{pack.version}</Button>
      {:else}
        <Button disabled={busy || !canTest} onclick={test}>{testing ? 'Testing…' : 'Test setup'}</Button>
      {/if}
      <button class="link dim" aria-label={'Remove ' + pack.name} disabled={busy || !!depends} onclick={() => configure()}>Remove</button>
    {:else if applicable}
      <span class="small dim">{toolStatus(target, pack.id, now)}</span>
      <Button aria-label={'Add ' + pack.name} disabled={busy} onclick={() => configure()}>Add</Button>
    {:else}
      <span class="small dim">Requires {pack.platforms.map(p => platforms[p]).join(' or ')}</span>
      {@render children()}
    {/if}
  </div>
</Card>

<style>
  :global(.surface.pack) { display: flex; flex-direction: column; padding: var(--panel-padding); gap: 12px; font-size: 13px }
  p, .status { color: var(--soft); line-height: 1.55 }
  .status { display: grid; gap: 4px; padding-top: 10px; border-top: 1px solid var(--line) }
  details { color: var(--dim) }
  summary { cursor: pointer }
  .bottom { margin-top: auto; justify-content: space-between }
</style>
