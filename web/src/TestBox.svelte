<script lang="ts">
  import { api, message } from './api'
  import { ops } from './ops.svelte'
  import { boxModes, boxState, boxCleanup, lookWords, type Machine } from './environments'

  // The one test box block on a machine card. The Server card is the owner's
  // and offers the owner's choices; the Environments card is read-only.
  let { machine, owner = false, now, busy = false, changed }: {
    machine: Machine; owner?: boolean; now: number; busy?: boolean; changed: () => void
  } = $props()
  let box = $derived(machine.box)
  let working = $state(false)
  let error = $state('')
  let joining = $state(false)
  let account = $state('sf-test')

  async function act(path: string, body: object = {}) {
    if (working) return
    working = true
    error = ''
    try {
      await api('/machines/' + machine.id + '/test-box' + path, body, AbortSignal.timeout(240_000))
      joining = false
      changed()
    } catch (e) { error = message(e) }
    finally { working = false }
  }
  function cleanUp() {
    ops.start('Test box ' + machine.name + ' has changes left after a run. Help me clean it up.')
  }
</script>

{#if box}
  <section class="box" aria-label={'Test box ' + machine.name}>
    <div class="row wrap">
      <span class="chip">Test box · {boxModes[box.mode]}</span>
      <strong class={{ warn: box.state === 'needs_look', accent: box.state === 'in_use', dim: box.state === 'idle' }}>{boxState(box)}</strong>
      {#if box.waiting}<span class="small warn">{box.waiting} waiting</span>{/if}
    </div>
    {#if box.holder && !box.holder.other}
      <div class="small dim">{[box.holder.project, box.holder.login, box.holder.why].filter(Boolean).join(' · ')}</div>
    {/if}
    {#if box.state === 'needs_look' && box.look}
      <p class="small bad">{lookWords[box.look.reason]}</p>
      {#if owner && (box.look.residue?.length || box.look.credentials?.length || box.look.note)}
        <details class="small">
          <summary>Review</summary>
          <ul>
            {#each box.look.credentials ?? [] as path}<li>Saved credential: {path}</li>{/each}
            {#each box.look.residue ?? [] as item}<li>{item}</li>{/each}
            {#if box.look.more}<li>{box.look.more} more</li>{/if}
          </ul>
          {#if box.look.note}<p>Agent's note: {box.look.note}</p>{/if}
        </details>
      {/if}
    {:else if boxCleanup(box, now)}
      <div class="small dim">{boxCleanup(box, now)}</div>
    {/if}
    {#if owner}
      <div class="row wrap actions">
        {#if box.state === 'needs_look'}
          <button class="btn" disabled={busy || working} onclick={cleanUp}>Clean up with DevOps</button>
          <button class="btn primary" disabled={busy || working} onclick={() => act('/accept', { revision: box.revision })}>
            {working ? 'Checking…' : 'Accept as normal'}
          </button>
        {:else if box.state === 'in_use'}
          <button class="btn" disabled={busy || working} onclick={() => act('/release')}>Release</button>
        {:else}
          <button class="link dim" disabled={busy || working} onclick={() => act('', { revision: machine.revision, remove: true })}>Stop using as test box</button>
        {/if}
      </div>
    {/if}
    {#if error}<small role="alert" class="bad">{error}</small>{/if}
  </section>
{:else if owner && machine.kind === 'tailscale'}
  {#if joining}
    <section class="box" aria-label={'Use ' + machine.name + ' as a test box'}>
      <div class="row wrap">
        <label class="field grow">Reset
          <select aria-label="Reset">
            <option value="rolling">Rolling — no snapshots, checked cleanup</option>
            <option value="snapshots" disabled>Snapshots — reset after every run</option>
          </select>
        </label>
        <label class="field grow">Box account
          <input maxlength="32" bind:value={account}/>
        </label>
      </div>
      <div class="row wrap actions">
        <button class="btn" disabled={working} onclick={() => joining = false}>Cancel</button>
        <button class="btn primary" disabled={busy || working || !account.trim()}
          onclick={() => act('', { revision: machine.revision, reset: 'rolling', account: account.trim() })}>
          {working ? 'Checking…' : 'Save'}
        </button>
      </div>
      {#if error}<small role="alert" class="bad">{error}</small>{/if}
    </section>
  {:else}
    <div class="row actions"><button class="link" disabled={busy} onclick={() => joining = true}>Use as test box</button></div>
  {/if}
{/if}

<style>
  .box { display: grid; gap: 6px; padding-top: 12px; border-top: 1px solid var(--line); font-size: 13px }
  .chip { padding: 3px 8px; border-radius: 6px; font-size: 11px; font-weight: 550; color: var(--accent); background: var(--selection) }
  .actions { justify-content: flex-end; gap: 8px }
  ul { margin: 6px 0; padding-left: 18px; overflow-wrap: anywhere }
  details p { margin: 6px 0 0 }
  summary { cursor: pointer; color: var(--soft) }
  .field { display: grid; gap: 4px; flex-basis: 220px }
</style>
