<script lang="ts">
  import { Button, Field, Status } from './lib/ui'
  import { boxStatus } from './statusMap'
  import { api, ApiError, message } from './api'
  import { ops } from './ops.svelte'
  import { boxModes, boxState, boxCleanup, boxImages, guestTasks, lookWords, notStarted, powerWords, resetReasons, setupIssue, type Machine } from './environments'

  // The one test box block on a machine card. The Server card is the owner's
  // and offers the owner's choices; the Environments card is read-only.
  let { machine, owner = false, now, busy = false, globalPool = false, changed }: {
    machine: Pick<Machine, 'id' | 'name' | 'box'> & { revision?: number }
    owner?: boolean; globalPool?: boolean; now: number; busy?: boolean; changed: () => void
  } = $props()
  let box = $derived(machine.box)
  let removals = $derived(owner && box?.mode === 'rolling' && box.look?.temporary_removals)
  let working = $state(false)
  let error = $state('')
  let joining = $state(false)
  let task = $state<keyof typeof guestTasks>('prepare')
  let account = $state('sf-test')
  let reset = $state<'rolling' | 'snapshots'>('rolling')
  let vms = $state<{ name: string; power: string }[] | null>(null)
  let vm = $state('')
  let snapshots = $state<{ name: string; created: number | null }[] | null>(null)
  let snapshot = $state('')
  let linking = $state(false)
  // The state line already says that an idle machine is off.
  let facts = $derived(box ? [box.mode === 'snapshots' && boxImages(box, now),
    box.power && !(box.state === 'idle' && box.power === 'off') && powerWords[box.power]].filter(Boolean).join(' · ') : '')
  let resettable = $derived(box?.mode === 'snapshots' && box.look && (resetReasons as readonly string[]).includes(box.look.reason))

  async function act(path: string, body: object = {}) {
    if (working) return
    working = true
    error = ''
    try {
      // Adopting a snapshot boots the VM and checks it: allow a few minutes.
      const result = await api<{ ok: boolean }>('/machines/' + machine.id + '/test-box' + path, body, AbortSignal.timeout(900_000))
      if (path === '/recheck' && !result.ok) error = 'The box still needs attention. Review the remaining changes.'
      joining = linking = false
      changed()
    } catch (e) {
      error = message(e)
      if (path === '/accept' && e instanceof ApiError && e.status === 409) changed()
    } finally { working = false }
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
  async function pickVm() {
    linking = true
    vm = ''
    vms = (await load<{ vms: { name: string; power: string }[] }>('/vms'))?.vms ?? null
  }
  function save() {
    const body = { revision: machine.revision, reset, account: account.trim() }
    void act('', reset === 'snapshots' ? { ...body, vm, snapshot } : body)
  }
  function cleanUp() {
    ops.start(notStarted(box?.look ?? null) ? 'Test machine ' + machine.name + ' did not start. Help me check its VM.' : box?.mode === 'snapshots'
      ? 'Test box ' + machine.name + ' could not be reset. Help me check its VM.'
      : 'Test box ' + machine.name + ' has changes left after a run. Help me clean it up.')
  }
  const date = (seconds: number | null) => seconds ? new Date(seconds * 1000).toLocaleDateString() : ''
</script>

{#if box && !joining}
  <section class="box" aria-label={'Test box ' + machine.name}>
    <div class="row wrap">
      <span class="chip">Test box · {boxModes[box.mode]}</span>
      <strong><Status state={boxStatus(box)} label={boxState(box)} live={false} written/></strong>
      {#if box.waiting}<span class="small fact"><Status state="waiting" size="dense" decorative/>{box.waiting} waiting</span>{/if}
    </div>
    {#if facts}
      <div class="small dim">{facts}</div>
    {/if}
    {#if box.holder && !box.holder.other}
      <div class="small dim">{[box.holder.project, box.holder.login, box.holder.why].filter(Boolean).join(' · ')}</div>
    {/if}
    {#if box.state === 'needs_look' && box.look && box.live !== false}
      {#if !box.devops || box.cleanup_status}<p class="small bad">{notStarted(box.look) ? 'The machine did not start.' : lookWords[box.look.reason]}</p>{/if}
      {#if owner && setupIssue(box) && box.look.note}
        <p class="small detail">{box.look.note}</p>
      {/if}
      {#if removals}
        <!-- Replace the button with its list. An in-progress click on an
             older revision must never act on the replacement. -->
        {#key box.revision}
          <div class="small" aria-live="polite">
            <strong>Removed temporary directories</strong>
            <ul>
              {#each box.look.residue ?? [] as item}<li>{item}</li>{/each}
            </ul>
            {#if box.look.note}<p>Agent's note: {box.look.note}</p>{/if}
            <p>Accept only if you intended to discard all of these directories. This returns the box to the pool.</p>
            {#if !box.devops && box.look.residue?.length && !box.look.more && !box.look.credentials?.length}
              <Button value={box.revision} disabled={busy || working}
                onclick={event => act('/accept', { revision: Number(event.currentTarget.value) })}>
                {working ? 'Checking…' : 'Accept listed removals'}
              </Button>
            {/if}
          </div>
        {/key}
      {:else if owner && (box.look.residue?.length || box.look.credentials?.length || (box.look.note && !setupIssue(box)))}
        <details class="small">
          <summary>Review</summary>
          <ul>
            {#each box.look.credentials ?? [] as path}<li>Saved credential: {path}</li>{/each}
            {#each box.look.residue ?? [] as item}<li>{item}</li>{/each}
            {#if box.look.more}<li>{box.look.more} more</li>{/if}
          </ul>
          {#if box.look.note && !setupIssue(box)}<p>Agent's note: {box.look.note}</p>{/if}
        </details>
      {/if}
    {:else if boxCleanup(box, now)}
      <div class="small dim">{boxCleanup(box, now)}</div>
      {#if owner && box.cleanup?.temporary_removals?.length}
        <details class="small">
          <summary>Accepted removals ({box.cleanup.temporary_removals.length})</summary>
          <ul>{#each box.cleanup.temporary_removals as item}<li>{item}</li>{/each}</ul>
        </details>
      {/if}
    {/if}
    {#if globalPool && owner && box.live === false}
      <p class="small warn">Check the test tag and Tailscale connection for {machine.name}, then refresh counts.</p>
    {:else if globalPool && owner && !removals && box.state === 'needs_look' && !box.devops && box.mode === 'rolling'}
      <p class="small dim">Resolve the reported changes on {machine.name}, then choose Check again.</p>
    {/if}
    {#if owner && box.vm}
      <div class="row wrap small dim">
        <span>VM {box.vm}{box.recovery ? ' · recovery ' + box.recovery : ''}</span>
        {#if box.mode === 'rolling' && box.state !== 'in_use'}
          <button class="link dim" disabled={busy || working} onclick={() => act('/vm', { vm: '' })}>Not this VM</button>
        {/if}
      </div>
    {:else if owner && box.mode === 'rolling' && box.state !== 'in_use' && !linking}
      <div class="small"><button class="link dim" disabled={busy || working} onclick={pickVm}>Is this a VM on this server?</button></div>
    {:else if owner && box.mode === 'rolling' && linking}
      <div class="row wrap">
        <Field dense label="VM" class="grow">
          <select aria-label="This machine's VM" bind:value={vm} disabled={!vms}>
            <option value="" disabled>{vms ? (vms.length ? 'Choose a VM' : 'No VMs on this server') : 'Loading…'}</option>
            {#each vms ?? [] as v}<option value={v.name}>{v.name} · {powerWords[v.power as keyof typeof powerWords] ?? v.power}</option>{/each}
          </select>
        </Field>
        <Button disabled={working} onclick={() => linking = false}>Cancel</Button>
        <Button variant="primary" disabled={busy || working || !vm} onclick={() => act('/vm', { vm })}>{working ? 'Checking…' : 'Save'}</Button>
      </div>
      <p class="small dim">The server then starts it for a loan and shuts it down after. Pause the machine to work on it yourself.</p>
    {/if}
    {#if owner && box.missing?.length}
      <p class="small bad">A request is waiting. Other tests can still use this box.</p>
      {#each box.missing as tool}
        <p class="small detail">{tool === 'user_namespaces'
          ? 'The sandbox check failed. Check Bubblewrap and the guest’s user namespace policy.'
          : 'The host found no ' + tool + ' and has no installer for it. Provide it on the box account’s PATH.'}</p>
      {/each}
      <p class="small dim">{box.mode === 'snapshots' ? 'The host checks again when the image changes.' : 'The host checks again automatically.'}</p>
    {/if}
    {#if owner && box.live !== false}
      {#if box.upkeep}
        <div class="row wrap small">
          <span>{guestTasks[box.upkeep]} queued for the next idle period</span>
          <Button disabled={busy || working} onclick={() => act('/upkeep', { revision: box.revision, task: 'cancel' })}>Cancel upkeep</Button>
        </div>
      {:else if (box.state === 'idle' || box.state === 'in_use') && box.platform !== 'windows'}
        <details class="small">
          <summary>Guest maintenance</summary>
          <p>Runs once when idle. The host checks the result without starting a chat.</p>
          <div class="row wrap">
            <Field dense label="Action" class="grow">
              <select aria-label="Guest maintenance action" bind:value={task}>
                <option value="prepare">Prepare guest</option>
                {#if box.platform === 'linux'}
                  <option value="update">Update packages</option>
                  {#if box.mode === 'rolling'}<option value="reboot">Restart guest</option>{/if}
                {/if}
              </select>
            </Field>
            <Button disabled={busy || working || !task} onclick={() => act('/upkeep', { revision: box.revision, task })}>Run when idle</Button>
          </div>
        </details>
      {/if}
      <div class="row wrap actions">
        {#if box.state === 'needs_look' && box.devops}
          <span class="dim small">The host will check the result automatically.</span>
        {:else if box.state === 'needs_look' && resettable}
          {#if !globalPool && !setupIssue(box)}
            <Button disabled={busy || working} onclick={cleanUp}>Clean up with DevOps</Button>
          {/if}
          <Button variant="primary" disabled={busy || working} onclick={() => act('/reset', { revision: box.revision })}>
            {working ? 'Resetting…' : 'Reset now'}
          </Button>
        {:else if box.state === 'needs_look' && box.mode === 'rolling'}
          {#if box.first_login}
            <Button disabled={busy || working} onclick={() => {
              account = box?.account ?? 'sf-test'
              reset = 'rolling'
              joining = true
            }}>Change box account</Button>
          {/if}
          <Button variant={setupIssue(box) ? 'primary' : 'default'} disabled={busy || working} onclick={() => act('/recheck', { revision: box.revision })}>
            {working ? 'Checking…' : 'Check again'}
          </Button>
          {#if !removals && !setupIssue(box) && notStarted(box.look)}
            {#if !globalPool}<Button disabled={busy || working} onclick={cleanUp}>Check with DevOps</Button>{/if}
          {:else if !removals && !setupIssue(box) && box.look?.reason !== 'credentials'}
            <Button disabled={busy || working} onclick={() => act('/accept', { revision: box.revision })}>
              {working ? 'Checking…' : 'Accept as normal'}
            </Button>
            {#if !globalPool}<Button variant="primary" disabled={busy || working} onclick={cleanUp}>Clean up with DevOps</Button>{/if}
          {/if}
        {:else if box.state === 'in_use'}
          <Button disabled={busy || working} onclick={() => act('/release')}>Release</Button>
        {:else}
          {#if box.previous && box.state === 'idle'}
            <button class="link dim" disabled={busy || working} title="Swap the current Fresh image with the one before it"
              onclick={() => act('/previous', { revision: box.revision })}>Use the earlier Fresh image</button>
          {/if}
          {#if box.mode === 'rolling'}
            <button class="link dim" disabled={busy || working}
              onclick={() => { account = box?.account ?? 'sf-test'; reset = 'rolling'; joining = true }}>Configure test box</button>
          {/if}
        {/if}
      </div>
    {/if}
    {#if error}<small role="alert" class="bad">{error}</small>{/if}
  </section>
{:else if owner && joining && box?.live !== false}
  <section class="box" aria-label={'Use ' + machine.name + ' as a test box'}>
    <div class="row wrap">
      {#if !box?.first_login}
        <Field dense label="Reset" class="grow">
          <select aria-label="Reset" value={reset} onchange={e => chooseMode(e.currentTarget.value as 'rolling' | 'snapshots')}>
            <option value="rolling">Rolling — checked cleanup</option>
            <option value="snapshots">Snapshots — reset after every run</option>
          </select>
        </Field>
      {/if}
      <Field dense label="Box account" class="grow">
        <input maxlength="32" bind:value={account}/>
      </Field>
    </div>
    {#if reset === 'snapshots'}
      <div class="row wrap">
        <Field dense label="VM" class="grow">
          <select aria-label="VM" value={vm} disabled={!vms} onchange={e => chooseVm(e.currentTarget.value)}>
            <option value="" disabled>{vms ? (vms.length ? 'Choose a VM' : 'No VMs on this server') : 'Loading…'}</option>
            {#each vms ?? [] as v}<option value={v.name}>{v.name} · {powerWords[v.power as keyof typeof powerWords] ?? v.power}</option>{/each}
          </select>
        </Field>
        <Field dense label="Start from snapshot" class="grow">
          <select aria-label="Start from snapshot" bind:value={snapshot} disabled={!snapshots}>
            <option value="" disabled>{!vm ? 'Choose a VM first' : !snapshots ? 'Loading…' : snapshots.length ? 'Choose a snapshot' : 'No snapshot taken with the VM off'}</option>
            {#each snapshots ?? [] as s}<option value={s.name}>{s.name}{s.created ? ' · ' + date(s.created) : ''}</option>{/each}
          </select>
        </Field>
      </div>
      <p class="small dim">The VM is reset to this snapshot after every run. The snapshot itself is never changed.</p>
    {/if}
    <div class="row wrap actions">
      <Button disabled={working} onclick={() => joining = false}>Cancel</Button>
      <Button variant="primary" disabled={busy || working || !account.trim() || (reset === 'snapshots' && !snapshot)} onclick={save}>
        {working ? 'Checking…' : 'Save'}
      </Button>
    </div>
    {#if error}<small role="alert" class="bad">{error}</small>{/if}
  </section>
{/if}

<style>
  .box { display: grid; gap: 6px; padding-top: 12px; border-top: 1px solid var(--line); font-size: 13px }
  .chip { padding: 3px 8px; border-radius: 6px; font-size: 11px; font-weight: 550; color: var(--accent); background: var(--selection) }
  .actions { justify-content: flex-end; gap: 8px }
  ul { margin: 6px 0; padding-left: 18px; overflow-wrap: anywhere }
  details p { margin: 6px 0 0 }
  summary { cursor: pointer; color: var(--soft) }
  .box :global(.field) { flex-basis: 220px; min-width: 0 }
  .box select { min-width: 0; max-width: 100% }
  p { margin: 0 }
  .detail { overflow-wrap: anywhere }
</style>
