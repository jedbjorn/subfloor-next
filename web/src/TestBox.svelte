<script lang="ts">
  import { Status } from './lib/ui'
  import { boxStates } from './statusMap'
  import { api, message } from './api'
  import { ops } from './ops.svelte'
  import { boxModes, boxState, boxCleanup, boxImages, lookWords, powerWords, resetReasons, type Machine } from './environments'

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
  let reset = $state<'rolling' | 'snapshots'>('rolling')
  let vms = $state<{ name: string; power: string }[] | null>(null)
  let vm = $state('')
  let snapshots = $state<{ name: string; created: number | null }[] | null>(null)
  let snapshot = $state('')
  let resettable = $derived(box?.mode === 'snapshots' && box.look && (resetReasons as readonly string[]).includes(box.look.reason))

  async function act(path: string, body: object = {}) {
    if (working) return
    working = true
    error = ''
    try {
      // Adopting a snapshot boots the VM and checks it: allow a few minutes.
      await api('/machines/' + machine.id + '/test-box' + path, body, AbortSignal.timeout(900_000))
      joining = false
      changed()
    } catch (e) { error = message(e) }
    finally { working = false }
  }
  async function load<T>(path: string): Promise<T | null> {
    error = ''
    try { return await api<T>('/machines/' + machine.id + '/test-box' + path) }
    catch (e) { error = message(e); return null }
  }
  async function chooseMode(value: 'rolling' | 'snapshots') {
    reset = value
    if (value === 'snapshots' && !vms) vms = (await load<{ vms: { name: string; power: string }[] }>('/vms'))?.vms ?? null
  }
  async function chooseVm(name: string) {
    vm = name
    snapshot = ''
    snapshots = null
    if (name) snapshots = (await load<{ snapshots: { name: string; created: number | null }[] }>('/snapshots?vm=' + encodeURIComponent(name)))?.snapshots ?? null
  }
  function save() {
    const body = { revision: machine.revision, reset, account: account.trim() }
    void act('', reset === 'snapshots' ? { ...body, vm, snapshot } : body)
  }
  function cleanUp() {
    ops.start(box?.mode === 'snapshots'
      ? 'Test box ' + machine.name + ' could not be reset. Help me check its VM.'
      : 'Test box ' + machine.name + ' has changes left after a run. Help me clean it up.')
  }
  const date = (seconds: number | null) => seconds ? new Date(seconds * 1000).toLocaleDateString() : ''
</script>

{#if box}
  <section class="box" aria-label={'Test box ' + machine.name}>
    <div class="row wrap">
      <span class="chip">Test box · {boxModes[box.mode]}</span>
      <strong><Status state={boxStates[box.state]} label={boxState(box)} live={false} written/></strong>
      {#if box.waiting}<span class="small fact"><Status state="waiting" size="dense" decorative/>{box.waiting} waiting</span>{/if}
    </div>
    {#if box.mode === 'snapshots'}
      <div class="small dim">{[boxImages(box, now), box.power && powerWords[box.power]].filter(Boolean).join(' · ')}</div>
    {/if}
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
    {#if owner && box.vm}
      <div class="small dim">VM {box.vm}{box.recovery ? ' · recovery ' + box.recovery : ''}</div>
    {/if}
    {#if owner}
      <div class="row wrap actions">
        {#if box.state === 'needs_look' && resettable}
          <button class="btn" disabled={busy || working} onclick={cleanUp}>Clean up with DevOps</button>
          <button class="btn primary" disabled={busy || working} onclick={() => act('/reset', { revision: box.revision })}>
            {working ? 'Resetting…' : 'Reset now'}
          </button>
        {:else if box.state === 'needs_look'}
          <button class="btn" disabled={busy || working} onclick={() => act('/accept', { revision: box.revision })}>
            {working ? 'Checking…' : 'Accept as normal'}
          </button>
          <button class="btn primary" disabled={busy || working} onclick={cleanUp}>Clean up with DevOps</button>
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
          <select aria-label="Reset" value={reset} onchange={e => chooseMode(e.currentTarget.value as 'rolling' | 'snapshots')}>
            <option value="rolling">Rolling — no snapshots, checked cleanup</option>
            <option value="snapshots">Snapshots — reset after every run</option>
          </select>
        </label>
        <label class="field grow">Box account
          <input maxlength="32" bind:value={account}/>
        </label>
      </div>
      {#if reset === 'snapshots'}
        <div class="row wrap">
          <label class="field grow">VM
            <select aria-label="VM" value={vm} disabled={!vms} onchange={e => chooseVm(e.currentTarget.value)}>
              <option value="" disabled>{vms ? (vms.length ? 'Choose a VM' : 'No VMs on this server') : 'Loading…'}</option>
              {#each vms ?? [] as v}<option value={v.name}>{v.name} · {powerWords[v.power as keyof typeof powerWords] ?? v.power}</option>{/each}
            </select>
          </label>
          <label class="field grow">Start from snapshot
            <select aria-label="Start from snapshot" bind:value={snapshot} disabled={!snapshots}>
              <option value="" disabled>{!vm ? 'Choose a VM first' : !snapshots ? 'Loading…' : snapshots.length ? 'Choose a snapshot' : 'No snapshot taken with the VM off'}</option>
              {#each snapshots ?? [] as s}<option value={s.name}>{s.name}{s.created ? ' · ' + date(s.created) : ''}</option>{/each}
            </select>
          </label>
        </div>
        <p class="small dim">The VM is reset to this snapshot after every run. The snapshot itself is never changed.</p>
      {/if}
      <div class="row wrap actions">
        <button class="btn" disabled={working} onclick={() => joining = false}>Cancel</button>
        <button class="btn primary" disabled={busy || working || !account.trim() || (reset === 'snapshots' && !snapshot)} onclick={save}>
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
  .field { display: grid; gap: 4px; flex-basis: 220px; min-width: 0 }
  .field select { min-width: 0; max-width: 100% }
  p { margin: 0 }
</style>
